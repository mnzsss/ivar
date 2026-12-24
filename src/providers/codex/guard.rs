use camino::Utf8PathBuf;
use serde::Deserialize;

use crate::domain::guard::{GuardDecision, GuardOutcome, ToolRequest};
use crate::error::Failure;

/// Codex `PreToolUse` input, measured against codex-cli 0.172.0 with a real
/// `codex exec` against a mock Responses server: `session_id`, `turn_id`,
/// `cwd`, `hook_event_name`, `tool_name`, `tool_input` and `tool_use_id`.
/// A shell call arrives as `tool_name: "Bash"` with
/// `tool_input: {"command": "…"}`.
#[derive(Debug, Deserialize)]
struct CodexHookInput {
    tool_name: String,
    tool_input: serde_json::Value,
    cwd: Option<Utf8PathBuf>,
    session_id: Option<String>,
    /// The thread of a spawned subagent, whose `session_id` is its root's.
    agent_id: Option<String>,
    tool_use_id: Option<String>,
}

/// The headers of a Codex patch that name a file it touches.
const PATCH_FILE_HEADERS: [&str; 4] = [
    "*** Add File: ",
    "*** Update File: ",
    "*** Delete File: ",
    "*** Move to: ",
];

pub(crate) fn parse_tool_request(
    stdin_json: &str,
) -> Result<(ToolRequest, Option<Utf8PathBuf>), Failure> {
    let input: CodexHookInput = serde_json::from_str(stdin_json)
        .map_err(|e| Failure::blocked("guard.parse", format!("invalid Codex hook JSON: {e}")))?;
    let mut targets = Vec::new();
    if crate::domain::guard::is_structured_write(&input.tool_name) {
        targets.extend(patch_targets(&input.tool_input));
    }
    if let Some(path) = input.tool_input.get("file_path").and_then(|v| v.as_str()) {
        targets.push(Utf8PathBuf::from(path));
    }
    let writes = crate::domain::guard::is_structured_write(&input.tool_name);
    let req = ToolRequest {
        search_pattern: crate::providers::extract_search_pattern(
            &input.tool_name,
            &input.tool_input,
        ),
        tool: input.tool_name,
        targets,
        writes,
        input: input.tool_input,
        agent: input.agent_id.or(input.session_id),
        call_id: input.tool_use_id,
    };
    Ok((req, input.cwd))
}

/// Every file a Codex `apply_patch` call names. The patch text is the call's
/// `command` (the field the shell tool uses too), with paths relative to the
/// hook's `cwd` (measured against codex-cli 0.173.0 with a live model);
/// `input` and `patch` are read as well, and a bare string input is the
/// patch itself. A write whose
/// targets cannot be found has none, and the guard then decides on the tool
/// alone.
fn patch_targets(tool_input: &serde_json::Value) -> Vec<Utf8PathBuf> {
    let patch = match tool_input {
        serde_json::Value::String(text) => Some(text.as_str()),
        other => ["command", "input", "patch"]
            .iter()
            .find_map(|key| other.get(key).and_then(serde_json::Value::as_str)),
    };
    patch
        .into_iter()
        .flat_map(str::lines)
        .filter_map(|line| {
            PATCH_FILE_HEADERS
                .iter()
                .find_map(|header| line.strip_prefix(header))
        })
        .map(|path| Utf8PathBuf::from(path.trim()))
        .collect()
}

/// Codex reads the decision from JSON on exit 0. A deny is
/// `permissionDecision: "deny"` with a reason; Codex rejects
/// `permissionDecision: "allow"` ("unsupported"), so an allow carries no
/// decision at all — only the repository instructions, as `additionalContext`,
/// or `{}`. Measured against codex-cli 0.172.0: a deny blocks the call and the
/// model sees `Command blocked by PreToolUse hook: <reason>`.
pub(crate) fn render_decision(decision: &GuardDecision, context: Option<&str>) -> GuardOutcome {
    let body = match decision {
        GuardDecision::Allow => render_context(context).body,
        GuardDecision::Deny { reason } => serde_json::json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            }
        })
        .to_string(),
    };
    GuardOutcome {
        body,
        exit_zero: true,
    }
}

/// Context with no decision.
pub(crate) fn render_context(context: Option<&str>) -> GuardOutcome {
    let body = match context {
        Some(context) => serde_json::json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "additionalContext": context,
            }
        }),
        None => serde_json::json!({}),
    };
    GuardOutcome {
        body: body.to_string(),
        exit_zero: true,
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/providers/codex/guard.rs"]
mod tests;
