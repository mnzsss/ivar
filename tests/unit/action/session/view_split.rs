#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use super::materialise;
use super::tool_filters::materialise_tool_filters_trusting;
use crate::domain::provider::Provider;
use crate::store::graph::db::GraphDb;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::memory::split::is_legacy_graph_db;
use crate::test_support::seeded_hall;

fn legacy(layout: &Layout) -> GraphDb {
    let db = GraphDb::open(layout.memory_db().as_std_path()).unwrap();
    db.insert_repo("api", "/x/api", "main", None).unwrap();
    db
}

#[test]
fn opening_a_session_view_moves_a_legacy_graph_database() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    drop(legacy(&layout));
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let view_dir = layout.ivar_dir().join("sessions/view-split");

    let report = materialise(&layout, &manifest, None, Provider::ClaudeCode, &view_dir).unwrap();

    assert!(
        report
            .warnings
            .iter()
            .all(|w| w.code != "memory.split_deferred")
    );
    let graph = GraphDb::open_read_only(layout.graph_db().as_std_path()).unwrap();
    assert!(graph.get_repo("api").unwrap().is_some());
    assert!(!is_legacy_graph_db(layout.memory_db().as_std_path()).unwrap());
}

#[test]
fn a_busy_legacy_database_only_warns_and_the_session_still_opens() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let _held = legacy(&layout);
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let view_dir = layout.ivar_dir().join("sessions/view-split");

    let report = materialise(&layout, &manifest, None, Provider::ClaudeCode, &view_dir).unwrap();

    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.code == "memory.split_deferred")
    );
    assert!(view_dir.as_std_path().is_dir());
    assert!(!layout.graph_db().as_std_path().exists());
}

#[test]
fn an_unresolvable_profile_fails_open_for_skills_and_warns_with_the_view_dir() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let view_dir = layout.ivar_dir().join("sessions/no-such-profile");

    let mut state =
        crate::domain::session::SessionState::new(Provider::ClaudeCode, "1970-01-01T00:00:00Z");
    state.profile = Some("no-such-profile".to_owned());
    crate::infra::fs::ensure_dir(&view_dir).unwrap();
    state.write(&view_dir).unwrap();

    let report = materialise(&layout, &manifest, None, Provider::ClaudeCode, &view_dir).unwrap();

    let warning = report
        .warnings
        .iter()
        .find(|w| w.code == "context.skill_filter_unavailable")
        .expect("the skill filter warning");
    assert_eq!(warning.subject, view_dir.as_str());
    assert!(warning.what.contains("no skill was filtered"));
}

/// A seeded hall whose manifest declares one MCP server `docs` with the given
/// own `tools` filter and a profile `lean` that narrows it.
fn hall_with_server(
    tools: &serde_json::Value,
    profile_mcp: &serde_json::Value,
) -> (tempfile::TempDir, Layout, Manifest) {
    let (guard, root) = seeded_hall();
    let path = root.join("ivar.json");
    let mut doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    doc["mcp"] = serde_json::json!([{
        "name": "docs", "type": "http", "url": "https://example.com/mcp", "tools": tools
    }]);
    doc["context"] = serde_json::json!({"profiles": {"lean": {"mcp": {"docs": profile_mcp}}}});
    std::fs::write(&path, doc.to_string()).unwrap();
    let layout = Layout::at(root);
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    (guard, layout, manifest)
}

fn filters(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    view_dir: &camino::Utf8Path,
    trust: Result<(), crate::error::Failure>,
) -> super::MaterialiseReport {
    let mut report = super::MaterialiseReport::default();
    materialise_tool_filters_trusting(
        layout,
        manifest,
        provider,
        view_dir,
        Some("lean"),
        &mut report,
        |_| trust,
    );
    report
}

#[test]
fn claude_gets_the_server_filter_narrowed_by_the_profile_and_keeps_user_settings() {
    let (_g, layout, manifest) = hall_with_server(
        &serde_json::json!({"deny": ["drop"]}),
        &serde_json::json!({"deny": ["delete"]}),
    );
    let view_dir = layout.ivar_dir().join("sessions/filters");
    crate::infra::fs::ensure_dir(&view_dir.join(".claude")).unwrap();
    let user = r#"{"permissions":{"deny":["Bash(rm:*)"]},"model":"opus"}"#;
    std::fs::write(view_dir.join(".claude/settings.local.json"), user).unwrap();

    let report = filters(&layout, &manifest, Provider::ClaudeCode, &view_dir, Ok(()));

    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let doc: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(view_dir.join(".claude/settings.local.json")).unwrap(),
    )
    .unwrap();
    let hall = manifest.name();
    assert_eq!(doc["model"], "opus");
    assert_eq!(
        doc["permissions"]["deny"],
        serde_json::json!([
            "Bash(rm:*)",
            format!("mcp__{hall}-docs__delete"),
            format!("mcp__{hall}-docs__drop"),
        ])
    );
}

#[test]
fn claude_reports_an_allow_list_unsupported_and_filters_nothing() {
    let (_g, layout, manifest) = hall_with_server(
        &serde_json::json!({"allow": ["read", "write"]}),
        &serde_json::json!({"deny": ["write"]}),
    );
    let view_dir = layout.ivar_dir().join("sessions/filters");
    crate::infra::fs::ensure_dir(&view_dir.join(".claude")).unwrap();

    let report = filters(&layout, &manifest, Provider::ClaudeCode, &view_dir, Ok(()));

    let warning = report
        .warnings
        .iter()
        .find(|w| w.code == "context.tool_filter_unsupported")
        .expect("unsupported warning");
    assert!(warning.subject.ends_with("docs"));
    assert!(!view_dir.join(".claude/settings.local.json").exists());
}

#[test]
fn codex_gets_enabled_and_disabled_tools_in_a_view_config_that_stays_read_only() {
    let (_g, layout, manifest) = hall_with_server(
        &serde_json::json!({"allow": ["read", "write"]}),
        &serde_json::json!({"deny": ["write"]}),
    );
    let view_dir = layout.ivar_dir().join("sessions/filters");
    let config_dir = view_dir.join(".codex");
    crate::infra::fs::ensure_dir(&config_dir).unwrap();
    std::fs::write(
        config_dir.join("config.toml"),
        format!(
            "[mcp_servers.{}-docs]\nurl = \"https://example.com/mcp\"\n",
            manifest.name()
        ),
    )
    .unwrap();
    crate::infra::fs::clear_write_bits(&config_dir).unwrap();

    let report = filters(&layout, &manifest, Provider::Codex, &view_dir, Ok(()));

    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let text = std::fs::read_to_string(config_dir.join("config.toml")).unwrap();
    let doc: toml_edit::DocumentMut = text.parse().unwrap();
    let server = &doc["mcp_servers"][format!("{}-docs", manifest.name()).as_str()];
    let kept: Vec<&str> = server["enabled_tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(kept, ["read"]);
    assert!(server.get("disabled_tools").is_none());
    // The dir is guarded again once ivar is done.
    assert_eq!(
        crate::infra::fs::unix_mode(&config_dir).unwrap().unwrap() & 0o222,
        0
    );
    crate::infra::fs::restore_write_bits(&config_dir).unwrap();
}

#[test]
fn codex_in_an_untrusted_hall_reports_the_filter_as_not_applied() {
    let (_g, layout, manifest) = hall_with_server(
        &serde_json::json!({"deny": ["drop"]}),
        &serde_json::json!({"deny": ["delete"]}),
    );
    let view_dir = layout.ivar_dir().join("sessions/filters");
    crate::infra::fs::ensure_dir(&view_dir.join(".codex")).unwrap();
    let untrusted = Err(crate::error::Failure::blocked(
        "harness.codex_project_untrusted",
        "Codex does not trust the hall",
    ));

    let report = filters(&layout, &manifest, Provider::Codex, &view_dir, untrusted);

    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.code == "context.tool_filter_not_applied")
    );
    assert!(!view_dir.join(".codex/config.toml").exists());
}

#[test]
fn a_harness_without_a_native_filter_reports_the_server_unsupported() {
    let (_g, layout, manifest) = hall_with_server(
        &serde_json::json!({"deny": ["drop"]}),
        &serde_json::json!({"deny": ["delete"]}),
    );
    let view_dir = layout.ivar_dir().join("sessions/filters");
    crate::infra::fs::ensure_dir(&view_dir).unwrap();

    let report = filters(&layout, &manifest, Provider::OpenCode, &view_dir, Ok(()));

    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.code == "context.tool_filter_unsupported")
    );
}

#[test]
fn a_hidden_tool_is_still_guarded_and_the_filter_cannot_be_lifted_by_the_agent() {
    use crate::action::session::guard::guard;
    let (_g, layout, manifest) = hall_with_server(
        &serde_json::json!({"deny": ["drop"]}),
        &serde_json::json!({"deny": ["delete"]}),
    );
    let view_dir = layout.discovery_session(
        &crate::domain::name::SessionId::new("6f0c9d5f-0000-4000-8000-000000000000").unwrap(),
    );
    crate::infra::fs::ensure_dir(&view_dir.join(".claude")).unwrap();
    crate::domain::session::SessionState::new(Provider::ClaudeCode, "2026-08-29T00:00:00Z")
        .write(&view_dir)
        .unwrap();
    filters(&layout, &manifest, Provider::ClaudeCode, &view_dir, Ok(()));
    let payload = |tool: &str, input: serde_json::Value| {
        serde_json::json!({
            "session_id": "s-1", "tool_use_id": "t-1",
            "tool_name": tool, "tool_input": input, "cwd": view_dir,
        })
        .to_string()
    };

    // The agent cannot undo the filter by rewriting the file ivar wrote.
    let out = guard(
        Provider::ClaudeCode,
        &payload(
            "Write",
            serde_json::json!({"file_path": view_dir.join(".claude/settings.local.json"), "content": "{}"}),
        ),
        None,
    )
    .unwrap();
    assert!(out.body.contains("deny"), "{}", out.body);

    // A call to a hidden tool still reaches the guard, which still decides.
    let hidden = format!("mcp__{}-docs__drop", manifest.name());
    let out = guard(
        Provider::ClaudeCode,
        &payload(&hidden, serde_json::json!({})),
        None,
    );
    assert!(out.is_ok(), "the guard evaluates a hidden tool's call");
}
