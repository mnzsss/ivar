use super::*;
use serde_json::{Value, json};

const SESSION: &str = "6f0c9d5f-0000-4000-8000-000000000693";

fn run(layout: &Layout, tool: &str, path: &str, slice: Option<usize>) -> GuardOutcome {
    let payload = json!({
        "cwd": layout.root(),
        "tool_name": tool,
        "tool_input": {"file_path": path},
    });
    guard_with_session(
        Provider::ClaudeCode,
        &payload.to_string(),
        slice,
        Some(SESSION.to_owned()),
        None,
    )
    .unwrap()
}

#[test]
fn denial_is_sanitized_and_readable_as_a_session_observation() {
    let (_temp, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root);
    let secret = "guard-observation-test-secret";
    std::fs::write(layout.root().join(".env"), format!("TOKEN={secret}\n")).unwrap();
    let target = format!("blocked/{secret}");
    run(&layout, "Write", &target, None);
    run(&layout, "Write", &target, Some(1));

    let spool = std::fs::read_to_string(layout.memory_spool_dir().join("delivery.jsonl")).unwrap();
    assert_eq!(spool.lines().count(), 1);
    assert!(!spool.contains(secret));
    let line: Value = serde_json::from_str(&spool).unwrap();
    let body: Value = serde_json::from_str(line["body"].as_str().unwrap()).unwrap();
    assert_eq!(body["tool"], "Write");
    assert_eq!(body["check"], "path");
    assert!(body["targets"][0].as_str().unwrap().starts_with("blocked/"));
    assert!(!body["reason"].as_str().unwrap().is_empty());

    let result = crate::action::memory::mcp::call(
        &layout,
        "memory_read_session_observations",
        &json!({"session": SESSION}),
    )
    .unwrap();
    let result: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(result["observations"].as_array().unwrap().len(), 1);
    assert_eq!(result["observations"][0]["source_event"], "guard.denied");
}

#[test]
fn allow_does_not_spool_an_observation() {
    let (_temp, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root);
    let outcome = run(&layout, "Read", "notes.md", None);
    assert!(outcome.exit_zero);
    let response: Value = serde_json::from_str(&outcome.body).unwrap();
    assert_eq!(
        response["hookSpecificOutput"]["permissionDecision"],
        "allow"
    );
    assert!(!crate::store::memory::spool::has_pending(
        &layout.memory_spool_dir()
    ));
}

#[test]
fn spool_failure_preserves_the_guard_response() {
    let (_temp, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root);
    let expected = run(&layout, "Write", "blocked/file", None);
    assert!(expected.body.contains("deny"));
    let spool_file = layout.memory_spool_dir().join("delivery.jsonl");
    std::fs::remove_file(&spool_file).unwrap();
    std::fs::create_dir(&spool_file).unwrap();

    let actual = run(&layout, "Write", "blocked/file", None);
    assert_eq!(actual.body, expected.body);
    assert_eq!(actual.exit_zero, expected.exit_zero);
}
