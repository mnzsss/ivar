//! What a well-known URL answers, on a server that challenges nothing.

use super::*;

/// A loopback MCP server that serves `initialize` with no challenge and
/// answers every GET with `status` and `body`.
fn open_server_answering(status: &'static str, body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut reader = BufReader::new(stream.unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut length = 0;
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 2 {
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
                line.clear();
            }
            reader.read_exact(&mut vec![0; length]).unwrap();
            let (status, body) = if request_line.starts_with("POST ") {
                ("200 OK", "{}")
            } else {
                (status, body)
            };
            write!(
                reader.get_mut(),
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    format!("{base}/mcp")
}

/// The login of a server with no `oauth` block whose GETs answer this way: it
/// must fall back, never report that no login is needed.
fn refusal_when_metadata_answers(status: &'static str, body: &'static str) -> Failure {
    let url = open_server_answering(status, body);
    let ops = asking_the_server();
    let server = McpServerDef::new("docs", "http").url(&url);

    let failed = flow::run_internal_flow_pipeline(&ops, &server, "acme-docs")
        .expect_err("metadata that could not be read says nothing about a login");

    assert!(failed.falls_back);
    assert!(ops.written.borrow().is_none());
    failed.failure
}

#[test]
fn a_server_error_or_rate_limit_on_the_metadata_is_not_no_login() {
    for status in ["503 Service Unavailable", "429 Too Many Requests"] {
        let failure = refusal_when_metadata_answers(status, "");

        assert_eq!(failure.code, "mcp_oauth.discover_metadata", "{status}");
        assert!(failure.what.contains(&status[..3]), "{}", failure.what);
    }
}

#[test]
fn a_200_that_is_not_oauth_metadata_is_not_no_login() {
    for body in ["<html></html>", "{}", r#"{"authorization_servers":[]}"#] {
        let failure = refusal_when_metadata_answers("200 OK", body);

        assert!(
            failure.code.starts_with("mcp_oauth.resource_metadata"),
            "{body}: {}",
            failure.code
        );
    }
}
