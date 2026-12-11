#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use camino::Utf8Path;

use super::materialise;
use crate::action::session::view::MaterialiseReport;
use crate::domain::provider::Provider;
use crate::error::Failure;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::test_support::seeded_hall;

const POLICY: &str = "<!-- ivar:policy:start -->\nNever ship secrets.\n<!-- ivar:policy:end -->";

/// A hall with profiles `lean` and `docs` and one MCP server `docs`.
fn hall(profiles: &serde_json::Value) -> (tempfile::TempDir, Layout, Manifest) {
    let (guard, root) = seeded_hall();
    let path = root.join("ivar.json");
    let mut doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    doc["mcp"] = serde_json::json!([{
        "name": "docs", "type": "http", "url": "https://example.com/mcp"
    }]);
    doc["context"] = serde_json::json!({ "profiles": profiles });
    std::fs::write(&path, doc.to_string()).unwrap();
    std::fs::write(
        root.join("HALL.md"),
        format!("# Hall\n\n{POLICY}\n\nOther.\n"),
    )
    .unwrap();
    let layout = Layout::at(root);
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    (guard, layout, manifest)
}

fn two_profiles() -> serde_json::Value {
    serde_json::json!({
        "lean": {"mcp": {"docs": {"deny": ["drop"]}}},
        "docs": {"mcp": {"docs": {"deny": ["delete"]}}}
    })
}

fn view(layout: &Layout, provider: Provider) -> camino::Utf8PathBuf {
    let view_dir = layout.ivar_dir().join("sessions/agents");
    crate::infra::fs::ensure_dir(&view_dir.join(provider.config_dir())).unwrap();
    view_dir
}

fn run(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    view_dir: &Utf8Path,
    session: Option<&str>,
    trust: Result<(), Failure>,
) -> MaterialiseReport {
    let mut report = MaterialiseReport::default();
    materialise(
        layout,
        manifest,
        provider,
        view_dir,
        session,
        &mut report,
        |_| trust,
    );
    report
}

fn read(path: impl AsRef<std::path::Path>) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn a_hall_with_lean_and_docs_gets_both_agents_for_both_providers() {
    for (provider, dir, ext) in [
        (Provider::ClaudeCode, ".claude/agents", "md"),
        (Provider::Codex, ".codex/agents", "toml"),
    ] {
        let (_g, layout, manifest) = hall(&two_profiles());
        let view_dir = view(&layout, provider);
        run(&layout, &manifest, provider, &view_dir, None, Ok(()));
        for name in ["ivar-lean", "ivar-docs"] {
            let text = read(view_dir.join(dir).join(format!("{name}.{ext}")));
            assert!(text.contains(name), "{provider}: {text}");
            // Policy is in every agent.
            assert!(text.contains("Never ship secrets."), "{provider}: {text}");
        }
        assert!(!view_dir.join(dir).join(format!("ivar-all.{ext}")).exists());
    }
}

#[test]
fn an_agent_is_narrowed_to_the_intersection_with_the_session_profile() {
    let (_g, layout, manifest) = hall(&two_profiles());
    let view_dir = view(&layout, Provider::ClaudeCode);

    // Session under `docs` (denies `delete`); the agent `lean` denies `drop`.
    run(
        &layout,
        &manifest,
        Provider::ClaudeCode,
        &view_dir,
        Some("docs"),
        Ok(()),
    );

    let lean = read(view_dir.join(".claude/agents/ivar-lean.md"));
    let hall = manifest.name();
    assert!(lean.contains(&format!("mcp__{hall}-docs__drop")), "{lean}");
    assert!(
        lean.contains(&format!("mcp__{hall}-docs__delete")),
        "the session's own exclusion is never widened: {lean}"
    );
}

#[test]
fn an_allow_agent_wider_than_the_session_gets_the_overlap_only_under_codex() {
    let profiles = serde_json::json!({
        "wide": {"mcp": {"docs": {"allow": ["read", "write", "list"]}}},
        "narrow": {"mcp": {"docs": {"allow": ["read", "list"]}}}
    });
    let (_g, layout, manifest) = hall(&profiles);
    let view_dir = view(&layout, Provider::Codex);

    run(
        &layout,
        &manifest,
        Provider::Codex,
        &view_dir,
        Some("narrow"),
        Ok(()),
    );

    let wide = read(view_dir.join(".codex/agents/ivar-wide.toml"));
    let hall = manifest.name();
    let doc: toml_edit::DocumentMut = wide.parse().unwrap();
    let enabled: Vec<String> = doc["mcp_servers"][format!("{hall}-docs")]["enabled_tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(enabled, ["list", "read"], "{wide}");
}

#[test]
fn claude_reports_what_its_format_cannot_express_and_fakes_nothing() {
    let profiles = serde_json::json!({
        "wide": {
            "skills": {"allow": ["a"]},
            "mcp": {"docs": {"allow": ["read"]}}
        }
    });
    let (_g, layout, manifest) = hall(&profiles);
    let view_dir = view(&layout, Provider::ClaudeCode);

    let report = run(
        &layout,
        &manifest,
        Provider::ClaudeCode,
        &view_dir,
        None,
        Ok(()),
    );

    let partial: Vec<_> = report
        .warnings
        .iter()
        .filter(|w| w.code == "context.agent_partial")
        .collect();
    assert_eq!(partial.len(), 2, "{:?}", report.warnings);
    let text = read(view_dir.join(".claude/agents/ivar-wide.md"));
    assert!(!text.contains("disallowedTools"), "no faked filter: {text}");
    assert!(!text.contains("read"), "{text}");
}

#[test]
fn unsupported_harnesses_get_no_agent_and_say_so() {
    // CTX-R053: an unsupported mechanism is reported, and isolation is never faked.
    for provider in [Provider::OpenCode, Provider::Omp, Provider::T3] {
        let (_g, layout, manifest) = hall(&two_profiles());
        let view_dir = view(&layout, provider);
        let report = run(&layout, &manifest, provider, &view_dir, None, Ok(()));
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.code == "context.agent_unsupported"),
            "{provider}: {:?}",
            report.warnings
        );
        for dir in [
            ".claude/agents",
            ".codex/agents",
            ".opencode/agents",
            ".omp/agents",
        ] {
            assert!(!view_dir.join(dir).exists(), "{provider}: {dir}");
        }
    }
}

#[test]
fn a_user_written_agent_is_byte_identical_and_a_clash_is_kept() {
    let (_g, layout, manifest) = hall(&two_profiles());
    let view_dir = view(&layout, Provider::ClaudeCode);
    let agents = view_dir.join(".claude/agents");
    std::fs::create_dir_all(&agents).unwrap();
    let mine = "---\nname: reviewer\n---\nReview.\n";
    let clash = "---\nname: ivar-lean\n---\nMine.\n";
    std::fs::write(agents.join("reviewer.md"), mine).unwrap();
    std::fs::write(agents.join("ivar-lean.md"), clash).unwrap();
    std::fs::write(agents.join("ivar-notes.md"), "mine too").unwrap();

    let report = run(
        &layout,
        &manifest,
        Provider::ClaudeCode,
        &view_dir,
        None,
        Ok(()),
    );

    assert_eq!(read(agents.join("reviewer.md")), mine);
    assert_eq!(read(agents.join("ivar-lean.md")), clash);
    assert_eq!(read(agents.join("ivar-notes.md")), "mine too");
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.code == "context.agent_conflict")
    );
    assert!(agents.join("ivar-docs.md").is_file());
}

#[test]
fn removing_a_profile_removes_its_agent_files_on_the_next_run() {
    for (provider, dir, ext) in [
        (Provider::ClaudeCode, ".claude/agents", "md"),
        (Provider::Codex, ".codex/agents", "toml"),
    ] {
        let (_g, layout, manifest) = hall(&two_profiles());
        let view_dir = view(&layout, provider);
        run(&layout, &manifest, provider, &view_dir, None, Ok(()));
        let docs = view_dir.join(dir).join(format!("ivar-docs.{ext}"));
        assert!(docs.is_file());

        let path = layout.root().join("ivar.json");
        let mut doc: serde_json::Value = serde_json::from_str(&read(&path)).unwrap();
        doc["context"]["profiles"]
            .as_object_mut()
            .unwrap()
            .remove("docs");
        std::fs::write(&path, doc.to_string()).unwrap();
        let manifest = Manifest::read(&layout).unwrap().unwrap();
        run(&layout, &manifest, provider, &view_dir, None, Ok(()));

        assert!(!docs.exists(), "{provider}");
        assert!(
            view_dir
                .join(dir)
                .join(format!("ivar-lean.{ext}"))
                .is_file()
        );
    }
}

#[test]
fn a_second_run_rewrites_nothing_and_codex_stays_read_only() {
    let (_g, layout, manifest) = hall(&two_profiles());
    let view_dir = view(&layout, Provider::Codex);
    crate::infra::fs::clear_write_bits(&view_dir.join(".codex")).unwrap();
    run(&layout, &manifest, Provider::Codex, &view_dir, None, Ok(()));
    let file = view_dir.join(".codex/agents/ivar-lean.toml");
    let before = std::fs::metadata(&file).unwrap().modified().unwrap();

    run(&layout, &manifest, Provider::Codex, &view_dir, None, Ok(()));

    assert_eq!(
        std::fs::metadata(&file).unwrap().modified().unwrap(),
        before
    );
    for dir in [".codex", ".codex/agents"] {
        let mode = crate::infra::fs::unix_mode(&view_dir.join(dir))
            .unwrap()
            .unwrap();
        assert_eq!(mode & 0o222, 0, "{dir} is read-only again");
    }
}

#[test]
fn an_untrusted_codex_hall_gets_no_agent_and_loses_stale_ones() {
    let (_g, layout, manifest) = hall(&two_profiles());
    let view_dir = view(&layout, Provider::Codex);
    run(&layout, &manifest, Provider::Codex, &view_dir, None, Ok(()));

    let report = run(
        &layout,
        &manifest,
        Provider::Codex,
        &view_dir,
        None,
        Err(Failure::blocked("codex.hall_untrusted", "not trusted")),
    );

    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.code == "context.agent_not_applied")
    );
    assert!(!view_dir.join(".codex/agents/ivar-lean.toml").exists());
}

#[test]
fn a_hall_without_profiles_writes_nothing() {
    let (_g, layout, manifest) = hall(&serde_json::json!({}));
    let view_dir = view(&layout, Provider::ClaudeCode);

    let report = run(
        &layout,
        &manifest,
        Provider::ClaudeCode,
        &view_dir,
        None,
        Ok(()),
    );

    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert!(!view_dir.join(".claude/agents").exists());
}
