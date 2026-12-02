#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::parse;
use crate::providers::capture::{CaptureKind, ParseSkip};

/// Payloads as captured from a real `codex exec` (codex-cli 0.172.0).
const SESSION: &str = "01a22421-b26b-7a32-9ea8-0eca3f49ee27";

fn payload(extra: &str) -> String {
    format!(r#"{{"session_id":"{SESSION}","cwd":"/hall/view","model":"m",{extra}}}"#)
}

#[test]
fn session_start_is_started() {
    let event = parse(&payload(
        r#""hook_event_name":"SessionStart","source":"startup""#,
    ))
    .unwrap();
    assert_eq!(event.kind, CaptureKind::Started);
    assert_eq!(event.native_session_id, SESSION);
    assert_eq!(
        event.cwd.as_deref().map(camino::Utf8Path::as_str),
        Some("/hall/view")
    );
}

#[test]
fn user_prompt_submit_carries_the_prompt() {
    let event = parse(&payload(
        r#""hook_event_name":"UserPromptSubmit","prompt":"do it""#,
    ))
    .unwrap();
    assert_eq!(
        event.kind,
        CaptureKind::Prompted {
            text: "do it".to_owned()
        }
    );
}

#[test]
fn post_tool_use_keeps_a_string_response_unquoted() {
    let event = parse(&payload(
        r#""hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":{"command":"ls"},"tool_response":"a.txt""#,
    ))
    .unwrap();
    assert_eq!(
        event.kind,
        CaptureKind::Tool {
            name: "Bash".to_owned(),
            input: serde_json::json!({"command": "ls"}),
            failed: false,
            result: Some("a.txt".to_owned()),
        }
    );
}

#[test]
fn post_tool_use_serialises_a_structured_response() {
    let event = parse(&payload(
        r#""hook_event_name":"PostToolUse","tool_name":"mcp__a__b","tool_input":{},"tool_response":{"ok":true}"#,
    ))
    .unwrap();
    let CaptureKind::Tool { result, .. } = event.kind else {
        panic!("expected a tool event");
    };
    assert_eq!(result.as_deref(), Some(r#"{"ok":true}"#));
}

#[test]
fn session_end_carries_the_reason() {
    let event = parse(&payload(
        r#""hook_event_name":"SessionEnd","reason":"other""#,
    ))
    .unwrap();
    assert_eq!(
        event.kind,
        CaptureKind::Ended {
            reason: Some("other".to_owned())
        }
    );
}

#[test]
fn skips_what_it_cannot_use() {
    assert_eq!(parse("not json"), Err(ParseSkip("invalid payload")));
    assert_eq!(
        parse(r#"{"hook_event_name":"SessionStart"}"#),
        Err(ParseSkip("no session id"))
    );
    assert_eq!(
        parse(&payload(r#""hook_event_name":"Stop""#)),
        Err(ParseSkip("unsupported event"))
    );
    assert_eq!(
        parse(&payload(r#""hook_event_name":"UserPromptSubmit""#)),
        Err(ParseSkip("no prompt"))
    );
}
