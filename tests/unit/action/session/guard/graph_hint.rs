//! The one-time nudge from a repo search to the code graph.

use std::time::{Duration, SystemTime};

use super::super::graph_hint::GRAPH_EXPLORE_HINT;
use super::usage::session_env_in_hall;
use super::*;
use crate::action::session::instructions::CLAUDE_SLICE_CHARS;
use crate::store::graph::db::GraphDb;

const REPO: &str = ".ivar/repos/api/main";

fn indexed_hall() -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = hall_with_promoted_feature();
    GraphDb::open(Layout::at(root.clone()).graph_db().as_std_path()).unwrap();
    (guard, root)
}

/// Run one Claude tool call of `agent` from `cwd`: whether the guard allowed
/// it, and whether it carried the graph hint.
fn call(cwd: &Utf8Path, agent: &str, tool: &str, input: serde_json::Value) -> (bool, bool) {
    let payload = serde_json::json!({
        "session_id": "sess-main",
        "agent_id": agent,
        "tool_name": tool,
        "tool_input": input,
        "cwd": cwd,
    });
    let out = guard(Provider::ClaudeCode, &payload.to_string(), None).unwrap();
    let body: serde_json::Value = serde_json::from_str(&out.body).unwrap();
    let output = &body["hookSpecificOutput"];
    (
        output["permissionDecision"] == "allow",
        output["additionalContext"]
            .as_str()
            .is_some_and(|context| context.contains(GRAPH_EXPLORE_HINT)),
    )
}

fn bash(cwd: &Utf8Path, agent: &str, command: &str) -> (bool, bool) {
    call(
        cwd,
        agent,
        "Bash",
        serde_json::json!({ "command": command }),
    )
}

const HINTED: (bool, bool) = (true, true);
const PLAIN: (bool, bool) = (true, false);

/// The reported case: a subagent of a chat opened at the hall root, where the
/// guard resolves no `ivar` session.
#[test]
fn an_agent_outside_a_session_is_hinted_on_its_first_repo_search_only() {
    let (_guard, root) = indexed_hall();
    let search = format!("rg -n charge {REPO}");

    assert_eq!(bash(&root, "agent-1", &search), HINTED);
    assert_eq!(bash(&root, "agent-1", &search), PLAIN);
    assert_eq!(bash(&root, "agent-2", &search), HINTED);
    assert!(root.join(".ivar/context/graph-hint/agent-1").is_file());
}

#[test]
fn every_search_form_that_reaches_a_repo_is_hinted() {
    let (_guard, root) = indexed_hall();
    let repo = root.join(REPO);

    for (agent, tool, input) in [
        (
            "grep",
            "Grep",
            serde_json::json!({ "pattern": "charge", "path": repo }),
        ),
        (
            "glob",
            "Glob",
            serde_json::json!({ "pattern": "**/*.rs", "path": repo }),
        ),
        (
            "cd",
            "Bash",
            serde_json::json!({ "command": format!("cd {repo} && grep -rn charge src") }),
        ),
        (
            "git",
            "Bash",
            serde_json::json!({ "command": format!("cd {repo} && git grep -n charge") }),
        ),
        (
            "git-c",
            "Bash",
            serde_json::json!({ "command": format!("git -C {repo} grep -n charge | head") }),
        ),
    ] {
        assert_eq!(call(&root, agent, tool, input), HINTED, "{agent}");
    }
    assert_eq!(bash(&repo, "inside", "rg charge"), HINTED);
}

/// Each harness sends its own payload and reads the context from its own place.
#[test]
fn every_harness_receives_the_hint() {
    let (_guard, root) = indexed_hall();
    let command = format!("rg -n charge {REPO}");
    let codex = serde_json::json!({
        "session_id": "codex",
        "tool_name": "Bash",
        "tool_input": { "command": command },
        "cwd": root,
    });
    let opencode = serde_json::json!({
        "agent": "opencode",
        "tool": "bash",
        "args": { "command": command },
        "cwd": root,
    });
    let omp = serde_json::json!({
        "agent": "omp",
        "tool": "grep",
        "args": { "pattern": "charge", "path": REPO },
        "cwd": root,
    });

    // Up to its first quote the hint reads the same in JSON and in plain text.
    let start = GRAPH_EXPLORE_HINT.split('"').next().unwrap();
    for (provider, payload) in [
        (Provider::Codex, codex),
        (Provider::OpenCode, opencode),
        (Provider::Omp, omp),
    ] {
        let out = guard(provider, &payload.to_string(), None).unwrap();
        assert!(out.exit_zero, "{provider}");
        assert!(out.body.contains(start), "{provider}: {}", out.body);
    }
}

#[test]
fn a_graph_query_settles_the_agent() {
    let (_guard, root) = indexed_hall();
    let search = format!("rg -n charge {REPO}");

    let mcp = "mcp__acme-ivar__graph_explore";
    let query = serde_json::json!({ "query": "charge" });
    assert_eq!(call(&root, "mcp", mcp, query), PLAIN);
    assert_eq!(bash(&root, "mcp", &search), PLAIN);

    let cli = format!("cd {REPO} && ivar graph explore charge | head -50");
    assert_eq!(bash(&root, "cli", &cli), PLAIN);
    assert_eq!(bash(&root, "cli", &search), PLAIN);
}

#[test]
fn a_call_that_searches_no_repo_never_uses_up_the_hint() {
    let (_guard, root) = indexed_hall();
    let repo = root.join(REPO);

    for (cwd, command) in [
        (&root, "rg -n charge docs".to_owned()),
        (&root, format!("cat {REPO}/README.md")),
        (&root, format!("git -C {REPO} log --grep=charge")),
        (&repo, format!("rg -n charge {root}/docs/memory")),
    ] {
        assert_eq!(bash(cwd, "agent-1", &command), PLAIN, "{command}");
    }

    assert_eq!(bash(&repo, "agent-1", "rg -n charge"), HINTED);
}

#[test]
fn a_denied_search_does_not_use_up_the_hint() {
    let (_guard, root) = indexed_hall();

    let denied = format!("rg -n charge {REPO} > {REPO}/found.rs");
    assert_eq!(bash(&root, "agent-1", &denied), (false, false));

    let search = format!("rg -n charge {REPO}");
    assert_eq!(bash(&root, "agent-1", &search), HINTED);
}

/// A sandboxed session may write its view dir and not `.ivar/context/`.
#[test]
fn a_session_keeps_its_markers_in_its_view_dir() {
    let (_guard, root) = indexed_hall();
    let env = session_env_in_hall(&root, "6f0c9d5f-0000-4000-8000-0000000009a1");
    crate::domain::session::SessionState::new(Provider::ClaudeCode, "2026-12-24T00:00:00Z")
        .write(&env.view_dir)
        .unwrap();
    crate::infra::fs::create_symlink(&root.join(REPO), &env.view_dir.join("api")).unwrap();

    assert_eq!(bash(&env.view_dir, "agent-1", "rg -n charge api"), HINTED);
    assert_eq!(bash(&env.view_dir, "agent-1", "rg -n refund api"), PLAIN);
    assert!(
        env.view_dir
            .join(".claude/ivar/graph-hint/agent-1")
            .is_file()
    );
    assert!(!root.join(".ivar/context/graph-hint").exists());
}

#[test]
fn a_hall_without_a_graph_index_gives_no_hint() {
    let (_guard, root) = hall_with_promoted_feature();

    let search = format!("rg -n charge {REPO}");
    assert_eq!(bash(&root, "agent-1", &search), PLAIN);
}

#[test]
fn a_marker_that_cannot_be_written_costs_only_the_hint() {
    let (_guard, root) = indexed_hall();
    let blocked = Layout::at(root.clone()).graph_hint_dir();
    crate::infra::fs::ensure_dir(blocked.parent().unwrap()).unwrap();
    crate::infra::fs::write_text(&blocked, "a file where the directory goes").unwrap();

    let search = format!("rg -n charge {REPO}");
    assert_eq!(bash(&root, "agent-1", &search), PLAIN);
}

#[test]
fn a_marker_older_than_a_week_is_removed() {
    let (_guard, root) = indexed_hall();
    let search = format!("rg -n charge {REPO}");
    let markers = Layout::at(root.clone()).graph_hint_dir();
    for (agent, days) in [("old", 8), ("recent", 6)] {
        assert_eq!(bash(&root, agent, &search), HINTED);
        std::fs::File::options()
            .write(true)
            .open(markers.join(agent))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60))
            .unwrap();
    }

    assert_eq!(bash(&root, "agent-1", &search), HINTED);

    assert!(!markers.join("old").exists());
    assert!(markers.join("recent").exists());
}

/// Claude replaces hook context over about 10,000 chars with a 2 KB preview,
/// which would cost the call its repository instructions.
#[test]
fn the_hint_fits_after_a_full_instruction_slice() {
    let separator = 2;
    assert!(CLAUDE_SLICE_CHARS + separator + GRAPH_EXPLORE_HINT.chars().count() <= 10_000);
}

#[test]
fn the_hint_names_a_worktree_only_through_the_query() {
    // The agent's session wins over the cwd, so running from a worktree does
    // not read it.
    assert!(GRAPH_EXPLORE_HINT.contains("put its worktree path in the query"));
    assert!(!GRAPH_EXPLORE_HINT.contains("command from there"));
}
