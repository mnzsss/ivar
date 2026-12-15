//! Unit tests for the Claude Code usage importer.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;

fn assistant(request: &str, agent: Option<&str>, block: &str) -> String {
    let agent = agent.map_or_else(String::new, |a| format!(r#""agentId":"{a}","#));
    format!(
        r#"{{"type":"assistant","version":"2.1.347",{agent}"requestId":"{request}","message":{{"model":"claude-sonnet-5-5","content":[{{"type":"{block}"}}],"usage":{{"input_tokens":10,"cache_read_input_tokens":100,"cache_creation_input_tokens":20,"cache_creation":{{"ephemeral_1h_input_tokens":20}},"output_tokens":5}}}}}}"#
    )
}

fn lines(text: &[String]) -> impl Iterator<Item = io::Result<String>> + '_ {
    text.iter().cloned().map(Ok)
}

#[test]
fn the_lines_of_one_request_count_once_and_add_their_tool_calls() {
    let log = [
        assistant("r1", None, "text"),
        assistant("r1", None, "tool_use"),
        assistant("r1", None, "tool_use"),
        assistant("r2", Some("sub"), "text"),
        "{broken".to_owned(),
    ];

    let parsed = parse(lines(&log));

    assert_eq!(parsed.requests.len(), 2);
    let main = &parsed.requests[0];
    assert_eq!(
        (main.input, main.cache_read, main.output),
        (130, Some(100), 5)
    );
    assert_eq!(main.tool_calls, Some(2));
    assert_eq!(parsed.requests[1].agent_id, "sub");
    assert_eq!(parsed.lost_lines, 1);
    assert_eq!(parsed.harness_version.as_deref(), Some("2.1.347"));
    assert_eq!(parsed.reported_cost_usd, None);
}

#[test]
fn the_harness_cost_is_taken_unless_it_misses_a_model() {
    let cost = |unknown: bool| {
        let log = [format!(
            r#"{{"type":"cost-state","totalCostUSD":1.5,"hasUnknownModelCost":{unknown}}}"#
        )];
        parse(lines(&log)).reported_cost_usd
    };

    assert_eq!(cost(false), Some(1.5));
    assert_eq!(cost(true), None);
}

#[test]
fn the_parser_declares_the_versions_it_was_verified_against() {
    assert_eq!(DECLARATION.harness_version, "2.1.347");
    assert_eq!(
        crate::providers::codex::usage::DECLARATION.harness_version,
        "0.177.4"
    );
}
