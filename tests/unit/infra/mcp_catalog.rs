#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use crate::test_support::FakeTelegram;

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

#[test]
fn one_call_opens_a_session_and_returns_the_tool_result() {
    let server = FakeTelegram::start(vec![
        (200, r#"{"id":0,"result":{"protocolVersion":"2025-06-18"}}"#),
        (202, ""),
        (
            200,
            r#"{"id":1,"result":{"structuredContent":{"ok":true}}}"#,
        ),
    ]);

    let result = call(
        &server.api,
        Duration::from_secs(10),
        Some("secret"),
        "Read",
        &json!({"id": 7}),
    );

    assert_eq!(result, Ok(json!({"structuredContent": {"ok": true}})));
    let requests = server.requests();
    assert!(requests[0].contains(r#""method":"initialize""#));
    assert!(requests[1].contains(r#""method":"notifications/initialized""#));
    let (head, body) = requests[2].split_once("\r\n\r\n").unwrap();
    assert!(
        head.to_ascii_lowercase()
            .contains("authorization: bearer secret")
    );
    let body: Value = serde_json::from_str(body).unwrap();
    assert_eq!(body["method"], "tools/call");
    assert_eq!(
        body["params"],
        json!({"name": "Read", "arguments": {"id": 7}})
    );
}

#[test]
fn a_missing_login_and_a_refused_request_are_told_apart() {
    let server = FakeTelegram::start(vec![(401, "")]);
    let result = call(
        &server.api,
        Duration::from_secs(10),
        None,
        "Read",
        &json!({}),
    );
    assert_eq!(result, Err(Error::Unauthorized));

    let response = br#"{"id":1,"error":{"code":-32602,"message":"private token"}}"#;
    assert_eq!(
        read_response(&mut response.as_slice(), &json!(1), false),
        Err(Error::Rpc(-32602))
    );
}

#[test]
fn a_server_that_never_answers_a_call_times_out() {
    // The kernel accepts the connection, and nobody reads it.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", silent.local_addr().unwrap());

    let result = call(&url, Duration::from_millis(100), None, "Read", &json!({}));

    assert_eq!(result, Err(Error::Timeout));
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

/// A git hook that runs ivar has `GIT_DIR` set, and a server that runs git
/// would follow it to the hook's repository. The environment of this process is
/// shared by every test, so the test runs again in one that has it.
#[test]
fn a_local_server_does_not_get_the_repository_of_a_git_hook() {
    if std::env::var_os("GIT_DIR").is_none() {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "infra::mcp_catalog::tests::a_local_server_does_not_get_the_repository_of_a_git_hook",
            ])
            .env("GIT_DIR", "/hook/.git")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("1 passed"), "{stdout}");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let script = "echo \"${GIT_DIR-unset} $GIT_WORK_TREE\" > seen";

    // It ends without an answer, so there is no catalog.
    let result = local(
        dir.path(),
        "sh",
        &["-c".to_owned(), script.to_owned()],
        &[("GIT_WORK_TREE".to_owned(), "/asked/for".to_owned())],
        Duration::from_secs(10),
    );

    assert_eq!(result, Err(Error::Failed));
    let seen = std::fs::read_to_string(dir.path().join("seen")).unwrap();
    assert_eq!(seen, "unset /asked/for\n");
}
