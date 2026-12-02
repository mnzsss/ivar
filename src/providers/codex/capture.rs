use camino::Utf8PathBuf;
use serde::Deserialize;

use crate::providers::capture::{CaptureEvent, CaptureKind, ParseSkip};

/// Codex hook payload for the capture events. Measured against codex-cli
/// 0.172.0 (a real `codex exec` against a mock Responses server): the same
/// field names as Claude Code's — `hook_event_name`, `session_id`, `cwd`,
/// `prompt` (`UserPromptSubmit`), `tool_name`/`tool_input`/`tool_response`
/// (`PostToolUse`) and `reason` (`SessionEnd`). Codex has no
/// `PostToolUseFailure` event.
#[derive(Deserialize, Default)]
#[serde(default)]
struct CodexCapture {
    hook_event_name: Option<String>,
    session_id: Option<String>,
    cwd: Option<Utf8PathBuf>,
    prompt: Option<String>,
    tool_name: Option<String>,
    tool_input: Option<serde_json::Value>,
    tool_response: Option<serde_json::Value>,
    reason: Option<String>,
}

pub(crate) fn parse(stdin: &str) -> Result<CaptureEvent, ParseSkip> {
    let payload: CodexCapture =
        serde_json::from_str(stdin).map_err(|_| ParseSkip("invalid payload"))?;
    let native_session_id = payload.session_id.ok_or(ParseSkip("no session id"))?;
    let kind = match payload.hook_event_name.as_deref() {
        Some("SessionStart") => CaptureKind::Started,
        Some("UserPromptSubmit") => CaptureKind::Prompted {
            text: payload.prompt.ok_or(ParseSkip("no prompt"))?,
        },
        Some("PostToolUse") => CaptureKind::Tool {
            name: payload.tool_name.ok_or(ParseSkip("no tool name"))?,
            input: payload.tool_input.unwrap_or_default(),
            failed: false,
            result: payload.tool_response.map(|response| match response {
                serde_json::Value::String(text) => text,
                other => other.to_string(),
            }),
        },
        Some("SessionEnd") => CaptureKind::Ended {
            reason: payload.reason,
        },
        _ => return Err(ParseSkip("unsupported event")),
    };
    Ok(CaptureEvent {
        kind,
        native_session_id,
        cwd: payload.cwd,
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/providers/codex/capture.rs"]
mod tests;
