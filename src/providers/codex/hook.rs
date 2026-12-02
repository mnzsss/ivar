use crate::providers::ManagedArtifact;

/// The guard command Codex runs before every tool call.
pub(crate) const GUARD_COMMAND: &str = "ivar guard --provider codex";
/// `|| true` so an older `ivar` on PATH that does not know the subcommand
/// never blocks a prompt.
const CAPTURE_COMMAND: &str = "ivar memory capture --provider codex || true";
const BRIEF_COMMAND: &str = "ivar memory brief --provider codex || true";

/// Codex keeps its hooks in `.codex/hooks.json` and `.codex/config.toml`,
/// which `harness::config` reconciles key by key. It has no standalone file
/// artifacts.
pub(crate) fn managed_artifacts() -> Vec<ManagedArtifact> {
    Vec::new()
}

/// The `hooks` value ivar owns in `.codex/hooks.json`: the guard on
/// `PreToolUse`, the memory brief on `SessionStart` and, with `capture`, the
/// capture hooks on `SessionStart`, `UserPromptSubmit`, `PostToolUse` and
/// `SessionEnd` (the events measured against codex-cli 0.172.0 that carry
/// the fields `providers::codex::capture` reads).
///
/// Unlike Claude Code there are no `--slice` entries: Codex puts no
/// per-entry size cap on a hook's output (`hooks/list` reports a null
/// `additionalContextLimit`), so one guard entry delivers everything.
pub(crate) fn hooks_doc(capture: bool) -> serde_json::Value {
    let command = |command: &str| serde_json::json!({ "type": "command", "command": command });
    let entry =
        |hooks: Vec<serde_json::Value>| serde_json::json!([{ "matcher": "", "hooks": hooks }]);

    let mut hooks = serde_json::Map::new();
    let mut session_start = Vec::new();
    if capture {
        session_start.push(command(CAPTURE_COMMAND));
    }
    session_start.push(command(BRIEF_COMMAND));
    hooks.insert("SessionStart".to_owned(), entry(session_start));
    if capture {
        for event in ["UserPromptSubmit", "PostToolUse", "SessionEnd"] {
            hooks.insert(event.to_owned(), entry(vec![command(CAPTURE_COMMAND)]));
        }
    }
    hooks.insert("PreToolUse".to_owned(), entry(vec![command(GUARD_COMMAND)]));
    serde_json::Value::Object(hooks)
}

#[cfg(test)]
#[path = "../../../tests/unit/providers/codex/hook.rs"]
mod tests;
