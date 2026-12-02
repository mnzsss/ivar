#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;

fn commands(hooks: &serde_json::Value, event: &str) -> Vec<String> {
    hooks[event]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|group| group["hooks"].as_array().into_iter().flatten())
        .filter_map(|handler| handler["command"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn the_guard_runs_before_every_tool_call() {
    for capture in [true, false] {
        let hooks = hooks_doc(capture);
        assert_eq!(commands(&hooks, "PreToolUse"), [GUARD_COMMAND]);
        assert_eq!(hooks["PreToolUse"][0]["matcher"], "");
    }
}

#[test]
fn capture_wires_the_four_events_codex_fires() {
    let hooks = hooks_doc(true);
    for event in [
        "SessionStart",
        "UserPromptSubmit",
        "PostToolUse",
        "SessionEnd",
    ] {
        assert!(
            commands(&hooks, event)
                .iter()
                .any(|command| command.starts_with("ivar memory capture --provider codex")),
            "{event} has no capture hook"
        );
    }
}

#[test]
fn without_capture_only_the_brief_and_the_guard_remain() {
    let hooks = hooks_doc(false);
    let events: Vec<&String> = hooks.as_object().unwrap().keys().collect();
    assert_eq!(events, ["PreToolUse", "SessionStart"]);
    assert_eq!(
        commands(&hooks, "SessionStart"),
        ["ivar memory brief --provider codex || true"]
    );
}

#[test]
fn codex_ships_no_standalone_artifacts() {
    assert!(managed_artifacts().is_empty());
}
