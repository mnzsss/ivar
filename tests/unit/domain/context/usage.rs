#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use super::*;

#[test]
fn a_native_session_round_trips_through_its_text() {
    let native = NativeSession::parse("claude-code:native-1_a").unwrap();
    assert_eq!(native.harness, Harness::ClaudeCode);
    assert_eq!(native.id, "native-1_a");
    assert_eq!(native.to_string(), "claude-code:native-1_a");
    assert_eq!(
        NativeSession::parse("codex:x").unwrap().harness,
        Harness::Codex
    );
}

#[test]
fn a_native_session_refuses_unknown_harnesses_and_unsafe_ids() {
    for text in [
        "",
        "claude-code",
        "claude-code:",
        "opencode:abc",
        "codex:a b",
        "codex:a/b",
        "codex:a:b",
    ] {
        assert!(NativeSession::parse(text).is_none(), "{text}");
    }
}
