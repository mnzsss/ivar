//! Unit tests for the Codex usage importer.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;

fn lines(text: &[&str]) -> impl Iterator<Item = io::Result<String>> {
    text.iter()
        .map(|l| Ok((*l).to_owned()))
        .collect::<Vec<_>>()
        .into_iter()
}

const META: &str =
    r#"{"type":"session_meta","payload":{"cli_version":"0.177.4","originator":"T3 Code"}}"#;
const TURN: &str = r#"{"type":"turn_context","payload":{"model":"gpt-x"}}"#;
const CALL: &str = r#"{"type":"response_item","payload":{"type":"function_call"}}"#;

fn count(total: u64) -> String {
    format!(
        r#"{{"type":"event_msg","payload":{{"type":"token_count","info":{{"model_context_window":1000,"total_token_usage":{{"total_tokens":{total}}},"last_token_usage":{{"input_tokens":50,"cached_input_tokens":40,"output_tokens":2}}}}}}}}"#
    )
}

#[test]
fn a_repeated_record_counts_once_and_the_events_beside_it_do_not_add() {
    let record = r#"{"type":"token_usage_record","payload":{"response_id":"a","usage":{"input_tokens":50,"cached_input_tokens":40,"output_tokens":2}}}"#;
    let event = count(52);

    let parsed = parse(lines(&[META, TURN, CALL, record, &event, record]));

    assert_eq!(parsed.requests.len(), 1);
    let r = &parsed.requests[0];
    assert_eq!((r.input, r.cache_read, r.output), (50, Some(40), 2));
    assert_eq!(r.model.as_deref(), Some("gpt-x"));
    assert_eq!(r.context_window, Some(1000));
    assert_eq!(r.tool_calls, None);
    assert_eq!(parsed.tool_calls, Some(1));
    assert_eq!(parsed.host.as_deref(), Some("T3 Code"));
}

#[test]
fn without_records_only_a_moved_total_counts() {
    let (first, again, next) = (count(52), count(52), count(104));

    let parsed = parse(lines(&[META, &first, &again, &next, "{broken"]));

    assert_eq!(parsed.requests.len(), 2);
    assert_eq!(parsed.lost_lines, 1);
}

#[test]
fn identity_names_the_rollout_and_its_parent_only_for_a_subagent() {
    let top = r#"{"type":"session_meta","payload":{"id":"p","source":"vscode"}}"#;
    let child = r#"{"type":"session_meta","payload":{"id":"c","source":{"subagent":{"thread_spawn":{"parent_thread_id":"p","depth":1}}}}}"#;

    assert_eq!(identity(top), Some(("p".to_owned(), None)));
    assert_eq!(
        identity(child),
        Some(("c".to_owned(), Some("p".to_owned())))
    );
    assert_eq!(identity(r#"{"type":"turn_context","payload":{}}"#), None);
    assert_eq!(identity("not json"), None);
}
