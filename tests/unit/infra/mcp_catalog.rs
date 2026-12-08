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

#[cfg(target_os = "linux")]
#[test]
fn a_timed_out_server_is_stopped_with_the_processes_it_started() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("child.pid");
    // A wrapper that starts the real server as a child and never answers.
    let script = format!("sleep 30 & echo $! > {}; wait", pid_file.display());

    let result = local(
        dir.path(),
        "sh",
        &["-c".to_owned(), script],
        &[],
        Duration::from_millis(300),
    );

    assert_eq!(result, Err(Error::Timeout));
    let pid = std::fs::read_to_string(&pid_file).unwrap();
    let alive = |pid: &str| std::path::Path::new(&format!("/proc/{}", pid.trim())).exists();
    let since = Instant::now();
    while alive(&pid) && since.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        !alive(&pid),
        "the server's child {pid} outlived the timeout"
    );
}
