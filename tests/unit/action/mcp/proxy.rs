#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::VecDeque;
use std::io::{Cursor, Read};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;

#[path = "proxy/errors.rs"]
mod errors;
#[path = "proxy/hall_tokens.rs"]
mod hall_tokens;
#[path = "proxy/session.rs"]
mod session;

/// The proxy's stdout, readable while `serve` still runs.
#[derive(Clone, Default)]
struct Output(Arc<Mutex<Vec<u8>>>);

impl Output {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }

    fn lines(&self) -> Vec<String> {
        self.text().lines().map(str::to_owned).collect()
    }

    fn wait_for(&self, needle: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !self.text().contains(needle) {
            assert!(Instant::now() < deadline, "no {needle} on stdout");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl std::io::Write for Output {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Clone)]
struct Request {
    headers: Vec<(String, String)>,
    body: String,
}

type Answer = dyn Fn(&Request) -> Result<UpstreamResponse, Failure> + Send + Sync;

struct Upstream {
    answer: Box<Answer>,
    seen: Mutex<Vec<Request>>,
}

impl Upstream {
    fn new(
        answer: impl Fn(&Request) -> Result<UpstreamResponse, Failure> + Send + Sync + 'static,
    ) -> Self {
        Self {
            answer: Box::new(answer),
            seen: Mutex::default(),
        }
    }

    fn seen(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }
}

impl McpUpstream for Upstream {
    fn post(&self, headers: &[(String, String)], body: &str) -> Result<UpstreamResponse, Failure> {
        let request = Request {
            headers: headers.to_vec(),
            body: body.to_owned(),
        };
        self.seen.lock().unwrap().push(request.clone());
        (self.answer)(&request)
    }
}

struct FakeTokens {
    stored: Option<&'static str>,
    after_rejection: Option<&'static str>,
    asked: Mutex<Vec<Option<String>>>,
}

impl FakeTokens {
    fn new(stored: Option<&'static str>, after_rejection: Option<&'static str>) -> Self {
        Self {
            stored,
            after_rejection,
            asked: Mutex::default(),
        }
    }

    fn valid() -> Self {
        Self::new(Some("at-1"), None)
    }

    fn asked(&self) -> Vec<Option<String>> {
        self.asked.lock().unwrap().clone()
    }
}

impl TokenSource for FakeTokens {
    fn token(&self, rejected: Option<&str>) -> Result<Option<String>, Failure> {
        self.asked.lock().unwrap().push(rejected.map(str::to_owned));
        let token = match rejected {
            None => self.stored,
            Some(_) => self.after_rejection,
        };
        Ok(token.map(str::to_owned))
    }
}

fn reply(status: u16, content_type: &str, body: &str) -> UpstreamResponse {
    UpstreamResponse {
        status,
        session_id: None,
        content_type: Some(content_type.to_owned()),
        body: Box::new(Cursor::new(body.as_bytes().to_vec())),
    }
}

fn json_reply(body: &str) -> UpstreamResponse {
    reply(200, "application/json", body)
}

fn run(input: &str, upstream: &Upstream, tokens: &(dyn TokenSource + Sync)) -> Vec<String> {
    let output = Output::default();
    serve(input.as_bytes(), output.clone(), upstream, tokens, "linear").unwrap();
    output.lines()
}

fn sent<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    request
        .headers
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

#[test]
fn forwards_a_request_with_the_token_and_writes_a_json_reply_as_one_line() {
    let upstream = Upstream::new(|_| {
        Ok(json_reply(
            "{\n  \"jsonrpc\": \"2.0\",\n  \"id\": 1,\n  \"result\": {}\n}\n",
        ))
    });
    let line = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;

    let out = run(&format!("{line}\n"), &upstream, &FakeTokens::valid());

    assert_eq!(
        out,
        [r#"{   "jsonrpc": "2.0",   "id": 1,   "result": {} }"#]
    );
    let seen = upstream.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].body, line);
    let expected = [
        ("Content-Type", "application/json"),
        ("Accept", "application/json, text/event-stream"),
        ("Authorization", "Bearer at-1"),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned()));
    assert_eq!(seen[0].headers, expected);
}

const NOTE: &str = r#"{"jsonrpc":"2.0","method":"notifications/progress","params":{"progress":1}}"#;
const RESULT: &str = r#"{"jsonrpc":"2.0","id":1,"result":{}}"#;

/// A body that records what stdout held each time the next chunk was asked for.
struct Chunked {
    chunks: VecDeque<String>,
    output: Output,
    written: Arc<Mutex<Vec<String>>>,
}

impl Read for Chunked {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let Some(chunk) = self.chunks.pop_front() else {
            return Ok(0);
        };
        self.written.lock().unwrap().push(self.output.text());
        buf[..chunk.len()].copy_from_slice(chunk.as_bytes());
        Ok(chunk.len())
    }
}

#[test]
fn writes_each_event_of_a_stream_before_the_next_one_arrives() {
    let output = Output::default();
    let written = Arc::new(Mutex::new(Vec::new()));
    let (probe, log) = (output.clone(), Arc::clone(&written));
    let upstream = Upstream::new(move |_| {
        Ok(UpstreamResponse {
            status: 200,
            session_id: None,
            content_type: Some("text/event-stream; charset=utf-8".to_owned()),
            body: Box::new(Chunked {
                chunks: [NOTE, RESULT]
                    .map(|message| format!("event: message\ndata: {message}\n\n"))
                    .into(),
                output: probe.clone(),
                written: Arc::clone(&log),
            }),
        })
    });

    serve(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\"}\n".as_bytes(),
        output.clone(),
        &upstream,
        &FakeTokens::valid(),
        "linear",
    )
    .unwrap();

    assert_eq!(
        *written.lock().unwrap(),
        [String::new(), format!("{NOTE}\n")]
    );
    assert_eq!(output.lines(), [NOTE, RESULT]);
}

#[test]
fn joins_the_data_lines_of_an_event_into_one_line() {
    let upstream = Upstream::new(|_| {
        Ok(reply(
            200,
            "text/event-stream",
            "data: {\"jsonrpc\":\"2.0\",\"id\":1,\r\ndata:\"result\":{}}\r\n\r\n",
        ))
    });

    let out = run(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n",
        &upstream,
        &FakeTokens::valid(),
    );

    assert_eq!(out, [r#"{"jsonrpc":"2.0","id":1, "result":{}}"#]);
}

const INITIALIZE: &str =
    r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#;

fn handshake_reply(id: u8) -> UpstreamResponse {
    let mut response = json_reply(&format!(
        r#"{{"jsonrpc":"2.0","id":{id},"result":{{"protocolVersion":"2025-06-18"}}}}"#
    ));
    response.session_id = Some("sess-1".to_owned());
    response
}

#[test]
fn keeps_the_session_id_and_protocol_version_of_the_handshake() {
    let upstream = Upstream::new(|request| {
        if request.body.contains(r#""method":"initialize""#) {
            std::thread::sleep(Duration::from_millis(100));
            Ok(handshake_reply(1))
        } else {
            Ok(json_reply(r#"{"jsonrpc":"2.0","id":2,"result":{}}"#))
        }
    });
    let list = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;

    run(
        &format!("{INITIALIZE}\n{list}\n"),
        &upstream,
        &FakeTokens::valid(),
    );

    let seen = upstream.seen();
    assert_eq!(sent(&seen[0], "Mcp-Session-Id"), None);
    assert_eq!(sent(&seen[0], "MCP-Protocol-Version"), None);
    assert_eq!(seen[1].body, list);
    assert_eq!(sent(&seen[1], "Mcp-Session-Id"), Some("sess-1"));
    assert_eq!(sent(&seen[1], "MCP-Protocol-Version"), Some("2025-06-18"));
    assert_eq!(sent(&seen[1], "Mcp-Method"), None);
}

#[test]
fn a_new_initialize_sends_nothing_of_the_previous_session() {
    let upstream = Upstream::new(|_| Ok(handshake_reply(1)));

    run(
        &format!("{INITIALIZE}\n{INITIALIZE}\n"),
        &upstream,
        &FakeTokens::valid(),
    );

    let seen = upstream.seen();
    assert_eq!(seen.len(), 2);
    assert_eq!(sent(&seen[1], "Mcp-Session-Id"), None);
    assert_eq!(sent(&seen[1], "MCP-Protocol-Version"), None);
}

fn headers_sent_for(line: &str) -> Request {
    let upstream = Upstream::new(|_| Ok(json_reply(RESULT)));
    run(&format!("{line}\n"), &upstream, &FakeTokens::valid());
    upstream.seen().remove(0)
}

#[test]
fn derives_the_stateless_headers_from_the_request_body() {
    let request = headers_sent_for(
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"search","_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}"#,
    );

    assert_eq!(sent(&request, "MCP-Protocol-Version"), Some("2026-07-28"));
    assert_eq!(sent(&request, "Mcp-Method"), Some("tools/call"));
    assert_eq!(sent(&request, "Mcp-Name"), Some("search"));
}

#[test]
fn names_a_resource_request_by_its_uri() {
    let request = headers_sent_for(
        r#"{"jsonrpc":"2.0","id":1,"method":"resources/read","params":{"uri":"file:///notes.md","_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}"#,
    );

    assert_eq!(sent(&request, "Mcp-Method"), Some("resources/read"));
    assert_eq!(sent(&request, "Mcp-Name"), Some("file:///notes.md"));
}

#[test]
fn sends_no_mcp_name_for_a_request_that_names_nothing() {
    let request = headers_sent_for(
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}"#,
    );

    assert_eq!(sent(&request, "Mcp-Method"), Some("tools/list"));
    assert_eq!(sent(&request, "Mcp-Name"), None);
}

#[test]
fn writes_nothing_for_an_accepted_notification() {
    let upstream = Upstream::new(|_| Ok(reply(202, "application/json", "")));

    let out = run(
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
        &upstream,
        &FakeTokens::valid(),
    );

    assert!(out.is_empty(), "{out:?}");
    assert_eq!(upstream.seen().len(), 1);
}

#[test]
fn skips_a_blank_line_answers_a_non_json_one_and_keeps_serving() {
    let upstream = Upstream::new(|_| Ok(json_reply(RESULT)));
    let line = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;

    let out = run(
        &format!("\n   \nnot json\n{line}\n"),
        &upstream,
        &FakeTokens::valid(),
    );

    assert_eq!(out.len(), 2);
    assert_eq!(
        serde_json::from_str::<Value>(&out[0]).unwrap(),
        json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"parse error: a line on stdin is not JSON"}})
    );
    assert_eq!(out[1], RESULT);
    assert_eq!(upstream.seen().len(), 1);
}

#[test]
fn a_request_in_flight_does_not_block_a_later_one() {
    let output = Output::default();
    let probe = output.clone();
    let second = r#"{"jsonrpc":"2.0","id":2,"result":{}}"#;
    let upstream = Upstream::new(move |request| {
        if request.body.contains(r#""id":1"#) {
            // The first request answers only once the second reply is out.
            probe.wait_for(r#""id":2"#);
            Ok(json_reply(RESULT))
        } else {
            Ok(json_reply(r#"{"jsonrpc":"2.0","id":2,"result":{}}"#))
        }
    });

    serve(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\"}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\"}\n".as_bytes(),
        output.clone(),
        &upstream,
        &FakeTokens::valid(),
        "linear",
    )
    .unwrap();

    assert_eq!(output.lines(), [second, RESULT]);
}
