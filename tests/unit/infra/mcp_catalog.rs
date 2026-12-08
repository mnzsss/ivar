#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;

#[test]
fn stdio_initializes_and_follows_catalog_cursors() {
    let responses = [
        json!({"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": PROTOCOL}}),
        json!({"jsonrpc": "2.0", "method": "notifications/message"}),
        json!({"jsonrpc": "2.0", "id": 1, "result": {"tools": [{"name": "a"}], "nextCursor": "next"}}),
        json!({"jsonrpc": "2.0", "id": 2, "result": {"tools": [{"name": "b"}]}}),
    ].iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
    let mut written = Vec::new();

    let tools = stdio(&mut written, responses.as_bytes()).unwrap();

    assert_eq!(tools, [json!({"name": "a"}), json!({"name": "b"})]);
    let requests: Vec<Value> = String::from_utf8(written)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(requests[0]["method"], "initialize");
    assert_eq!(requests[1]["method"], "notifications/initialized");
    assert_eq!(requests[2]["method"], "tools/list");
    assert_eq!(requests[3]["params"]["cursor"], "next");
}

#[test]
fn event_stream_reads_the_requested_result_and_rpc_errors_are_redacted() {
    let response = b": comment\r\nevent: message\r\ndata: {\"id\":1,\r\ndata: \"result\":{\"tools\":[]}}\r\n\r\n";
    assert_eq!(
        read_response(&mut response.as_slice(), &json!(1), true),
        Ok(json!({"tools": []}))
    );
    let response = br#"{"id":1,"error":{"message":"private token"}}"#;
    assert_eq!(
        read_response(&mut response.as_slice(), &json!(1), false),
        Err(Error::Failed)
    );
}
