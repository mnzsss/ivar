#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;

/// A `PreToolUse` payload as a real `codex exec` sent it (codex-cli 0.172.0).
const BASH_PAYLOAD: &str = r#"{"session_id":"s-1","turn_id":"t-1","transcript_path":"/h/x.jsonl","cwd":"/tmp/mock/proj","hook_event_name":"PreToolUse","model":"mock","permission_mode":"bypassPermissions","tool_name":"Bash","tool_input":{"command":"echo hi > /tmp/mock/out/x.txt"},"tool_use_id":"call_2"}"#;

/// `apply_patch` payloads a real `codex exec` sent (codex-cli 0.173.0, a live
/// model asked to create then edit `notes/new.txt`; ids and paths shortened).
/// The patch is in `tool_input.command`, and its paths are relative to `cwd`.
const APPLY_PATCH_ADD_PAYLOAD: &str = r#"{"session_id":"01a23636-cf7c","turn_id":"01a23636-d360","transcript_path":"/h/.codex/sessions/rollout.jsonl","cwd":"/tmp/probe/proj","hook_event_name":"PreToolUse","model":"gpt-6.2-sol","permission_mode":"bypassPermissions","tool_name":"apply_patch","tool_input":{"command":"*** Begin Patch\n*** Add File: notes/new.txt\n+hello\n*** End Patch"},"tool_use_id":"exec-9838ccf2"}"#;
const APPLY_PATCH_UPDATE_PAYLOAD: &str = r#"{"session_id":"01a23636-cf7c","turn_id":"01a23636-d360","transcript_path":"/h/.codex/sessions/rollout.jsonl","cwd":"/tmp/probe/proj","hook_event_name":"PreToolUse","model":"gpt-6.2-sol","permission_mode":"bypassPermissions","tool_name":"apply_patch","tool_input":{"command":"*** Begin Patch\n*** Update File: notes/new.txt\n@@\n-hello\n+bye\n*** End Patch"},"tool_use_id":"exec-24a39511"}"#;

#[test]
fn a_real_apply_patch_is_a_write_to_its_relative_targets() {
    for payload in [APPLY_PATCH_ADD_PAYLOAD, APPLY_PATCH_UPDATE_PAYLOAD] {
        let (req, cwd) = parse_tool_request(payload).unwrap();
        assert_eq!(req.tool, "apply_patch");
        assert!(req.writes);
        assert_eq!(req.targets, [Utf8PathBuf::from("notes/new.txt")]);
        assert_eq!(req.agent.as_deref(), Some("01a23636-cf7c"));
        assert_eq!(
            cwd.as_deref().map(camino::Utf8Path::as_str),
            Some("/tmp/probe/proj")
        );
    }
}

#[test]
fn a_shell_call_keeps_input_session_and_call_id() {
    let (req, cwd) = parse_tool_request(BASH_PAYLOAD).unwrap();
    assert_eq!(req.tool, "Bash");
    assert!(!req.writes);
    assert!(req.targets.is_empty());
    assert_eq!(
        req.input,
        serde_json::json!({"command": "echo hi > /tmp/mock/out/x.txt"})
    );
    assert_eq!(req.agent.as_deref(), Some("s-1"));
    assert_eq!(req.call_id.as_deref(), Some("call_2"));
    assert_eq!(
        cwd.as_deref().map(camino::Utf8Path::as_str),
        Some("/tmp/mock/proj")
    );
}

/// A spawned subagent sends its root's `session_id` and its own `agent_id`
/// (`PreToolUseCommandInput` in codex-rs/hooks/src/schema.rs, rust-v0.180.0).
#[test]
fn a_subagent_is_keyed_by_its_own_agent_id() {
    let payload = BASH_PAYLOAD.replace(
        r#""turn_id":"t-1""#,
        r#""turn_id":"t-1","agent_id":"child-1","agent_type":"default""#,
    );
    let (req, _) = parse_tool_request(&payload).unwrap();
    assert_eq!(req.agent.as_deref(), Some("child-1"));
}

#[test]
fn a_shell_search_fills_the_search_pattern() {
    let json = r#"{"tool_name":"Bash","tool_input":{"command":"rg 'fn guard' src/"},"cwd":"/tmp"}"#;
    let (req, _) = parse_tool_request(json).unwrap();
    assert_eq!(req.search_pattern.as_deref(), Some("rg 'fn guard' src/"));
}

#[test]
fn apply_patch_targets_every_file_the_patch_names() {
    let patch = "*** Begin Patch\n*** Add File: /a/new.txt\n+x\n*** Update File: /a/old.txt\n*** Move to: /b/moved.txt\n@@\n-a\n+b\n*** Delete File: /a/gone.txt\n*** End Patch\n";
    let json = serde_json::json!({
        "tool_name": "apply_patch",
        "tool_input": {"command": patch},
        "cwd": "/a",
    })
    .to_string();
    let (req, _) = parse_tool_request(&json).unwrap();
    assert!(req.writes);
    let targets: Vec<&str> = req.targets.iter().map(|t| t.as_str()).collect();
    assert_eq!(
        targets,
        ["/a/new.txt", "/a/old.txt", "/b/moved.txt", "/a/gone.txt"]
    );
}

#[test]
fn apply_patch_reads_the_patch_from_input_too() {
    let json = serde_json::json!({
        "tool_name": "apply_patch",
        "tool_input": {"input": "*** Begin Patch\n*** Add File: /a/x\n+1\n*** End Patch"},
    })
    .to_string();
    let (req, _) = parse_tool_request(&json).unwrap();
    assert_eq!(req.targets.len(), 1);
}

#[test]
fn a_shell_command_naming_a_patch_header_is_not_a_write() {
    let json = serde_json::json!({
        "tool_name": "Bash",
        "tool_input": {"command": "echo '*** Add File: /etc/x'"},
    })
    .to_string();
    let (req, _) = parse_tool_request(&json).unwrap();
    assert!(!req.writes);
    assert!(req.targets.is_empty());
}

#[test]
fn an_invalid_payload_is_a_guard_parse_failure() {
    let failure = parse_tool_request("nope").unwrap_err();
    assert_eq!(failure.code, "guard.parse");
}

#[test]
fn a_deny_is_json_with_a_reason_and_exit_zero() {
    let outcome = render_decision(
        &GuardDecision::Deny {
            reason: "outside the writable set".to_owned(),
        },
        Some("ignored on deny"),
    );
    assert!(outcome.exit_zero);
    let body: serde_json::Value = serde_json::from_str(&outcome.body).unwrap();
    assert_eq!(
        body,
        serde_json::json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": "outside the writable set",
        }})
    );
}

/// Codex answers `permissionDecision: "allow"` with "unsupported", so an
/// allow carries no decision at all.
#[test]
fn an_allow_never_names_a_permission_decision() {
    let bare = render_decision(&GuardDecision::Allow, None);
    assert!(bare.exit_zero);
    assert_eq!(bare.body, "{}");

    let with_context = render_decision(&GuardDecision::Allow, Some("repo rules"));
    assert!(!with_context.body.contains("permissionDecision"));
    let body: serde_json::Value = serde_json::from_str(&with_context.body).unwrap();
    assert_eq!(
        body["hookSpecificOutput"]["additionalContext"],
        "repo rules"
    );
}
