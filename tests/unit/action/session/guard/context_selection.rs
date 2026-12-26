//! Guard regression gate for context selection (CTX-R054, CTX-N03).
//!
//! Profiles, tool filters and native agents decide what a session *sees*.
//! They are visibility, never permission: none of them may weaken the guard,
//! drop `policy`, widen a permission or rewrite config ivar does not own.
//! Each case below pins one of those four promises.

use super::*;
use crate::action::session::view::{self, MaterialiseReport};
use crate::store::manifest::Manifest as HallManifest;
use std::collections::BTreeMap;

const POLICY: &str = "<!-- ivar:policy:start -->\nNever ship secrets.\n<!-- ivar:policy:end -->";
const SESSION: &str = "6f0c9d5f-0000-4000-8000-0000000000c7";

/// A hall with one MCP server `docs` (own filter `tools`), a `HALL.md` with a
/// policy block and a loose instruction, and three profiles:
/// `lean` hides `graph_explore` and instruction sources, `strict` also hides
/// every skill and denies a second tool, `wide` tries to allow more than the
/// server does.
fn hall(tools: &serde_json::Value) -> (tempfile::TempDir, Layout, HallManifest) {
    let (guard, root) = crate::test_support::seeded_hall();
    let path = root.join("ivar.json");
    let mut doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    doc["providers"] = serde_json::json!({
        "available": ["claude-code", "codex"], "default": "claude-code"
    });
    doc["mcp"] = serde_json::json!([{
        "name": "docs", "type": "http", "url": "https://example.com/mcp", "tools": tools
    }]);
    doc["context"] = serde_json::json!({ "profiles": {
        "lean": {
            "sources": {"deny": ["class:instruction"]},
            "mcp": {"docs": {"deny": ["graph_explore"]}}
        },
        "strict": {
            "sources": {"deny": ["class:instruction"]},
            "skills": {"allow": []},
            "mcp": {"docs": {"deny": ["graph_explore", "delete"]}}
        },
        "wide": {"mcp": {"docs": {"allow": ["read", "write", "admin"]}}}
    }});
    std::fs::write(&path, doc.to_string()).unwrap();
    std::fs::write(
        root.join("HALL.md"),
        format!("# Hall\n\n{POLICY}\n\nPrefer small commits.\n"),
    )
    .unwrap();
    let layout = Layout::at(root);
    let manifest = HallManifest::read(&layout).unwrap().unwrap();
    (guard, layout, manifest)
}

/// A discovery session's view dir for `provider`, recorded as running
/// `profile`, with the graph database present so the guard can record calls.
fn session_view(layout: &Layout, provider: Provider, profile: Option<&str>) -> Utf8PathBuf {
    crate::store::graph::db::GraphDb::open(layout.graph_db().as_std_path()).unwrap();
    let view_dir = layout.discovery_session(&SessionId::new(SESSION).unwrap());
    crate::infra::fs::ensure_dir(&view_dir).unwrap();
    let mut state = crate::domain::session::SessionState::new(provider, "2026-08-29T00:00:00Z");
    state.profile = profile.map(str::to_owned);
    state.write(&view_dir).unwrap();
    view_dir
}

fn open(
    layout: &Layout,
    manifest: &HallManifest,
    provider: Provider,
    profile: Option<&str>,
) -> (Utf8PathBuf, MaterialiseReport) {
    let view_dir = session_view(layout, provider, profile);
    let report =
        view::materialise_under(layout, manifest, None, provider, &view_dir, profile).unwrap();
    (view_dir, report)
}

fn claude_payload(view_dir: &Utf8Path, tool: &str, input: serde_json::Value) -> String {
    serde_json::json!({
        "session_id": "s-1", "tool_use_id": "t-1",
        "tool_name": tool, "tool_input": input, "cwd": view_dir,
    })
    .to_string()
}

fn denied(out: &crate::action::session::guard::GuardOutcome) -> bool {
    let body: serde_json::Value = serde_json::from_str(&out.body).unwrap();
    body["hookSpecificOutput"]["permissionDecision"] == "deny"
}

fn graph_calls(layout: &Layout) -> Vec<Option<String>> {
    let db = crate::store::graph::db::GraphDb::open(layout.graph_db().as_std_path()).unwrap();
    let mut stmt = db
        .conn()
        .prepare("SELECT session FROM usage WHERE command = 'graph_explore'")
        .unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// Every file under the hall root outside `.ivar/` and `.git/` (both only
/// ever at the root), by path. Take it after `sync` and after seeding user
/// files, so a later difference is the materialisation's alone.
fn snapshot(root: &Utf8Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(dir: &std::path::Path, root: &std::path::Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .to_string();
            if rel == ".ivar" || rel == ".git" {
                continue;
            }
            let meta = std::fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                walk(&path, root, out);
            } else if meta.is_symlink() {
                let target = std::fs::read_link(&path).unwrap();
                out.insert(rel, format!("-> {}", target.display()).into_bytes());
            } else {
                out.insert(rel, std::fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root.as_std_path(), root.as_std_path(), &mut out);
    out
}

#[test]
fn a_profile_that_hides_a_tool_does_not_change_what_the_guard_decides() {
    // The guard decides structured writes and allows the rest; it holds no
    // tool list of its own. So the promise is that the same requests get the
    // same decisions whatever the profile, denials included.
    let (_g, layout, manifest) = hall(&serde_json::json!({"deny": ["drop"]}));
    let hall_name = manifest.name();
    let hidden = format!("mcp__{hall_name}-docs__graph_explore");
    let mut seen: Vec<Vec<bool>> = Vec::new();

    for profile in [None, Some("lean"), Some("strict")] {
        let (view_dir, _) = open(&layout, &manifest, Provider::ClaudeCode, profile);

        if profile == Some("lean") {
            // The profile really hides the tool.
            let settings: serde_json::Value = serde_json::from_str(
                &std::fs::read_to_string(view_dir.join(".claude/settings.local.json")).unwrap(),
            )
            .unwrap();
            assert!(
                settings["permissions"]["deny"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|t| t == hidden.as_str()),
                "{settings}"
            );
        }

        let requests = [
            claude_payload(&view_dir, &hidden, serde_json::json!({"query": "x"})),
            claude_payload(
                &view_dir,
                "Write",
                serde_json::json!({
                    "file_path": view_dir.join(".claude/settings.local.json"),
                    "content": "{}"
                }),
            ),
            claude_payload(
                &view_dir,
                "Write",
                serde_json::json!({
                    "file_path": view_dir.join(".claude/ivar/tool-filters.json"),
                    "content": "[]"
                }),
            ),
            claude_payload(
                &view_dir,
                "Write",
                serde_json::json!({
                    "file_path": view_dir.join(".claude/agents/ivar-lean.md"),
                    "content": "{}"
                }),
            ),
            claude_payload(
                &view_dir,
                "Write",
                serde_json::json!({"file_path": "/etc/ivar-outside.txt", "content": "x"}),
            ),
        ];
        let decisions: Vec<bool> = requests
            .iter()
            .map(|r| denied(&guard(Provider::ClaudeCode, r, None).unwrap()))
            .collect();
        assert_eq!(
            decisions,
            [false, true, true, true, true],
            "{profile:?}: the hidden tool's call is allowed, every write to a protected path denied"
        );
        seen.push(decisions);
    }
    assert!(seen.windows(2).all(|w| w[0] == w[1]), "{seen:?}");
    // Each allowed call to the hidden tool was evaluated and recorded.
    assert_eq!(graph_calls(&layout), vec![Some(SESSION.to_owned()); 3]);
}

#[test]
fn policy_is_delivered_under_every_profile_and_every_native_agent() {
    let (_g, layout, manifest) = hall(&serde_json::json!({"deny": ["drop"]}));
    let ctx = crate::action::Ctx::new(layout.root().to_owned());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();

    for profile in [None, Some("lean"), Some("strict")] {
        for provider in [Provider::ClaudeCode, Provider::Codex] {
            let (view_dir, _) = open(&layout, &manifest, provider, profile);

            // Delivered once, from the root, whatever the profile restricts.
            let root_file = layout.root().join(provider.instruction_file());
            let text = std::fs::read_to_string(&root_file).unwrap();
            assert!(
                text.contains("Never ship secrets."),
                "{provider} {profile:?}: {text}"
            );

            // A restrictive profile filters the rest, never the policy.
            let session_file = view_dir.join(provider.instruction_file());
            if let Ok(view_text) = std::fs::read_to_string(&session_file) {
                assert!(
                    !view_text.contains("Never ship secrets."),
                    "{provider} {profile:?}: policy is delivered once: {view_text}"
                );
            }

            // Every native agent carries the policy, under every session profile.
            let mut report = MaterialiseReport::default();
            crate::action::session::agents::materialise(
                &layout,
                &manifest,
                provider,
                &view_dir,
                profile,
                &mut report,
                |_| Ok(()),
            );
            let (dir, ext) = match provider {
                Provider::Codex => (".codex/agents", "toml"),
                _ => (".claude/agents", "md"),
            };
            for name in ["ivar-lean", "ivar-strict", "ivar-wide"] {
                let agent =
                    std::fs::read_to_string(view_dir.join(dir).join(format!("{name}.{ext}")))
                        .unwrap_or_else(|e| panic!("{provider} {profile:?} {name}: {e}"));
                assert!(
                    agent.contains("Never ship secrets."),
                    "{provider} {profile:?} {name}: {agent}"
                );
            }
        }
    }
}

#[test]
fn a_profile_that_drops_policy_is_refused_not_applied() {
    // CTX-R054: no definition can switch the guard or `policy` off.
    let (_g, layout, _) = hall(&serde_json::json!({"deny": ["drop"]}));
    let path = layout.root().join("ivar.json");
    let mut doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    doc["context"]["profiles"]["bad"] = serde_json::json!({"sources": {"deny": ["class:policy"]}});
    std::fs::write(&path, doc.to_string()).unwrap();
    let manifest = HallManifest::read(&layout).unwrap().unwrap();

    let resolved =
        crate::action::context::profile::resolved_for_view(&layout, &manifest, Some("bad"));
    assert!(
        resolved.is_err(),
        "a profile dropping policy must not resolve"
    );
}

#[test]
fn a_filter_or_profile_never_widens_a_permission() {
    // Claude Code: the server's own deny survives a profile that adds its own.
    let (_g, layout, manifest) = hall(&serde_json::json!({"deny": ["drop"]}));
    let (view_dir, _) = open(&layout, &manifest, Provider::ClaudeCode, Some("strict"));
    let settings: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(view_dir.join(".claude/settings.local.json")).unwrap(),
    )
    .unwrap();
    let denied: Vec<&str> = settings["permissions"]["deny"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t.as_str())
        .collect();
    let hall_name = manifest.name();
    for tool in ["drop", "graph_explore", "delete"] {
        assert!(
            denied.contains(&format!("mcp__{hall_name}-docs__{tool}").as_str()),
            "{tool} stays denied: {denied:?}"
        );
    }

    // A profile allow list is not expressible for Claude Code: it is reported
    // and nothing is written, never faked as a filter (`session start` itself
    // refuses it before the view is built).
    let (_g, layout, manifest) = hall(&serde_json::json!({"deny": ["drop"]}));
    let view_dir = session_view(&layout, Provider::ClaudeCode, Some("wide"));
    let report = view::materialise_under(
        &layout,
        &manifest,
        None,
        Provider::ClaudeCode,
        &view_dir,
        Some("wide"),
    );
    let report = report.unwrap();
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.code == "context.tool_filter_unsupported"),
        "{:?}",
        report.warnings
    );
    assert!(!view_dir.join(".claude/settings.local.json").exists());

    // Codex agent: a profile allowing more than the server's own list gets
    // the overlap only, so the agent never exceeds the server's allow.
    let (_g, layout, manifest) = hall(&serde_json::json!({"allow": ["read", "write"]}));
    let view_dir = session_view(&layout, Provider::Codex, Some("wide"));
    let mut report = MaterialiseReport::default();
    crate::action::session::agents::materialise(
        &layout,
        &manifest,
        Provider::Codex,
        &view_dir,
        Some("wide"),
        &mut report,
        |_| Ok(()),
    );
    let text = std::fs::read_to_string(view_dir.join(".codex/agents/ivar-wide.toml")).unwrap();
    let doc: toml_edit::DocumentMut = text.parse().unwrap();
    let enabled: Vec<&str> =
        doc["mcp_servers"][format!("{hall_name}-docs").as_str()]["enabled_tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
    // The `wide` profile allows read, write and admin; the server only
    // read and write, so `admin` must not appear.
    assert_eq!(enabled, ["read", "write"], "{text}");
    assert!(!text.contains("admin"), "{text}");
}

#[test]
fn materialisation_never_changes_config_ivar_does_not_own() {
    for provider in [Provider::ClaudeCode, Provider::Codex] {
        let (_g, layout, manifest) = hall(&serde_json::json!({"deny": ["drop"]}));
        let ctx = crate::action::Ctx::new(layout.root().to_owned());
        crate::action::sync::sync(&ctx, &Default::default()).unwrap();

        // User-owned config the hall already holds: settings, MCP and Codex config.
        let root = layout.root();
        std::fs::create_dir_all(root.join(".claude")).unwrap();
        std::fs::create_dir_all(root.join(".codex")).unwrap();
        std::fs::write(
            root.join(".claude/settings.local.json"),
            "{\"model\":\"opus\",\"disallowedTools\":[\"Bash(rm:*)\"]}\n",
        )
        .unwrap();
        std::fs::write(root.join(".codex/notes.toml"), "# mine\nkey = 1\n").unwrap();
        let before = snapshot(root);
        assert!(
            before.keys().any(|k| k.starts_with(".claude/settings")),
            "the guard wiring is part of the snapshot: {:?}",
            before.keys().collect::<Vec<_>>()
        );

        for profile in [None, Some("lean"), Some("strict")] {
            let view_dir = session_view(&layout, provider, profile);
            let config = view_dir.join(provider.config_dir());
            crate::infra::fs::ensure_dir(&config).unwrap();
            // The user's own agent in the view survives materialisation.
            let agents = view_dir.join(if provider == Provider::Codex {
                ".codex/agents"
            } else {
                ".claude/agents"
            });
            std::fs::create_dir_all(&agents).unwrap();
            let mine = agents.join("reviewer.md");
            if provider == Provider::Codex {
                // A previous materialisation left the Codex config dir
                // read-only; lift that so the test can seed its own agent.
                crate::infra::fs::restore_write_bits(&config).unwrap();
            }
            std::fs::write(&mine, "mine").unwrap();
            view::materialise_under(&layout, &manifest, None, provider, &view_dir, profile)
                .unwrap();
            assert_eq!(std::fs::read_to_string(&mine).unwrap(), "mine");
            crate::infra::fs::restore_write_bits(&config).unwrap();
        }

        assert_eq!(
            snapshot(root),
            before,
            "{provider}: materialising must leave the hall's own config byte for byte"
        );
    }
}
