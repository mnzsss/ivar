use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Barrier, mpsc};

use super::errors::{error_for, parsed};
use super::*;

const INITIALIZED: &str = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
const LIST: &str = r#"{"jsonrpc":"2.0","id":7,"method":"tools/list"}"#;
const CALL: &str = r#"{"jsonrpc":"2.0","id":8,"method":"tools/call"}"#;
const FIRST: &str = "2025-06-18";
const SECOND: &str = "2025-03-26";

fn opened(number: usize, version: &str) -> UpstreamResponse {
    let mut response = json_reply(&format!(
        r#"{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":"{version}"}}}}"#
    ));
    response.session_id = Some(format!("sess-{number}"));
    response
}

fn answer_to(request: &Request) -> UpstreamResponse {
    let message: Value = serde_json::from_str(&request.body).unwrap();
    match message.get("id") {
        Some(id) => json_reply(&format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{{}}}}"#)),
        None => reply(202, "application/json", ""),
    }
}

/// A legacy server that opens `sess-1`, `sess-2`, … and has forgotten every
/// session but `alive` by the time a request arrives. Notifications are accepted.
fn forgetful(alive: &'static str) -> Upstream {
    let handshakes = AtomicUsize::new(0);
    Upstream::new(move |request| {
        if request.body == INITIALIZE {
            let number = handshakes.fetch_add(1, Ordering::SeqCst) + 1;
            Ok(opened(number, if number == 1 { FIRST } else { SECOND }))
        } else if request.body != INITIALIZED && sent(request, "Mcp-Session-Id") != Some(alive) {
            Ok(reply(
                404,
                "application/json",
                r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32001,"message":"Session not found"}}"#,
            ))
        } else {
            Ok(answer_to(request))
        }
    })
}

fn first_handshake() -> Value {
    json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":FIRST}})
}

fn result_for(id: i64) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":{}})
}

fn bodies(seen: &[Request]) -> Vec<&str> {
    seen.iter().map(|request| request.body.as_str()).collect()
}

fn headers<'a>(seen: &'a [Request], name: &str) -> Vec<Option<&'a str>> {
    seen.iter().map(|request| sent(request, name)).collect()
}

#[test]
fn a_forgotten_session_is_reopened_and_the_request_repeats_once() {
    let upstream = forgetful("sess-2");

    let out = run(
        &format!("{INITIALIZE}\n{INITIALIZED}\n{LIST}\n"),
        &upstream,
        &FakeTokens::valid(),
    );

    assert_eq!(parsed(&out), [first_handshake(), result_for(7)]);
    let seen = upstream.seen();
    assert_eq!(
        bodies(&seen),
        [INITIALIZE, INITIALIZED, LIST, INITIALIZE, INITIALIZED, LIST]
    );
    assert_eq!(
        headers(&seen, "Mcp-Session-Id"),
        [
            None,
            Some("sess-1"),
            Some("sess-1"),
            None,
            Some("sess-2"),
            Some("sess-2")
        ]
    );
    assert_eq!(
        headers(&seen, "MCP-Protocol-Version"),
        [
            None,
            Some(FIRST),
            Some(FIRST),
            None,
            Some(SECOND),
            Some(SECOND)
        ]
    );
}

#[test]
fn only_a_handshake_that_was_completed_replays_the_notification() {
    let upstream = forgetful("sess-2");

    run(
        &format!("{INITIALIZE}\n{LIST}\n"),
        &upstream,
        &FakeTokens::valid(),
    );

    assert_eq!(
        bodies(&upstream.seen()),
        [INITIALIZE, LIST, INITIALIZE, LIST]
    );
}

#[test]
fn a_second_404_is_one_error_for_the_request_and_no_third_attempt() {
    let upstream = forgetful("never");

    let out = run(
        &format!("{INITIALIZE}\n{LIST}\n"),
        &upstream,
        &FakeTokens::valid(),
    );

    assert_eq!(
        parsed(&out),
        [
            first_handshake(),
            error_for(7, "the MCP server `linear` answered HTTP 404")
        ]
    );
    assert_eq!(upstream.seen().len(), 4);
}

#[test]
fn requests_that_lose_the_same_session_open_one_new_one() {
    let handshakes = AtomicUsize::new(0);
    let both_refused = Barrier::new(2);
    let upstream = Upstream::new(move |request| {
        if request.body == INITIALIZE {
            let number = handshakes.fetch_add(1, Ordering::SeqCst) + 1;
            if number > 1 {
                // Long enough for the other request to reach the replay too.
                std::thread::sleep(Duration::from_millis(200));
            }
            Ok(opened(number, FIRST))
        } else if sent(request, "Mcp-Session-Id") == Some("sess-1") {
            both_refused.wait();
            Ok(reply(404, "text/plain", ""))
        } else {
            Ok(answer_to(request))
        }
    });

    let out = run(
        &format!("{INITIALIZE}\n{LIST}\n{CALL}\n"),
        &upstream,
        &FakeTokens::valid(),
    );

    let replies = parsed(&out);
    assert_eq!(replies.len(), 3);
    assert!(replies.contains(&result_for(7)), "{replies:?}");
    assert!(replies.contains(&result_for(8)), "{replies:?}");
    let seen = upstream.seen();
    assert_eq!(seen.len(), 6);
    assert_eq!(
        bodies(&seen)
            .iter()
            .filter(|body| **body == INITIALIZE)
            .count(),
        2
    );
}

#[test]
fn a_404_on_a_request_with_no_session_is_not_repeated() {
    let upstream = Upstream::new(|_| Ok(reply(404, "text/plain", "")));

    let out = run(&format!("{LIST}\n"), &upstream, &FakeTokens::valid());

    assert_eq!(
        parsed(&out),
        [error_for(7, "the MCP server `linear` answered HTTP 404")]
    );
    assert_eq!(upstream.seen().len(), 1);
}

#[test]
fn a_stateless_request_answered_404_is_not_repeated() {
    const UNKNOWN: &str =
        r#"{"jsonrpc":"2.0","id":7,"error":{"code":-32601,"message":"Method not found"}}"#;
    const STATELESS: &str = r#"{"jsonrpc":"2.0","id":7,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}"#;
    let upstream = Upstream::new(|request| {
        if request.body == INITIALIZE {
            Ok(opened(1, FIRST))
        } else {
            Ok(reply(404, "application/json", UNKNOWN))
        }
    });

    let out = run(
        &format!("{INITIALIZE}\n{STATELESS}\n"),
        &upstream,
        &FakeTokens::valid(),
    );

    assert_eq!(out.len(), 2);
    assert_eq!(
        parsed(&out)[1],
        json!({"jsonrpc":"2.0","id":7,"error":{"code":-32601,"message":"Method not found"}})
    );
    let seen = upstream.seen();
    assert_eq!(seen.len(), 2);
    assert_eq!(sent(&seen[1], "Mcp-Session-Id"), Some("sess-1"));
}

/// An event stream the server keeps open: `first` arrives, then nothing until
/// the test sends more or drops the sender.
struct Held {
    first: Option<String>,
    more: mpsc::Receiver<String>,
}

impl Read for Held {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let chunk = self
            .first
            .take()
            .unwrap_or_else(|| self.more.recv().unwrap_or_default());
        buf[..chunk.len()].copy_from_slice(chunk.as_bytes());
        Ok(chunk.len())
    }
}

type Release = Mutex<Option<mpsc::Receiver<String>>>;

fn event(message: &str) -> String {
    format!("data: {message}\n\n")
}

fn held_open(first: &str, release: &Release) -> UpstreamResponse {
    let mut response = reply(200, "text/event-stream", "");
    response.body = Box::new(Held {
        first: Some(event(first)),
        more: release.lock().unwrap().take().unwrap(),
    });
    response
}

/// Run `serve` while a response stream is held open: once `awaited` is on
/// stdout, send `then` down the stream and close it.
fn run_held(
    input: &str,
    upstream: &Upstream,
    more: mpsc::Sender<String>,
    awaited: &str,
    then: Option<&str>,
) -> Vec<Value> {
    let output = Output::default();
    let tokens = FakeTokens::valid();
    std::thread::scope(|scope| {
        // Owned here, so a failed wait drops it and the stream ends.
        let more = more;
        let stdout = output.clone();
        scope.spawn(|| serve(input.as_bytes(), stdout, upstream, &tokens, "linear").unwrap());
        output.wait_for(awaited);
        if let Some(message) = then {
            more.send(event(message)).unwrap();
        }
    });
    parsed(&output.lines())
}

#[test]
fn an_initialize_stream_that_stays_open_does_not_hold_up_later_messages() {
    let (more, rest) = mpsc::channel();
    let release = Release::new(Some(rest));
    let upstream = Upstream::new(move |request| {
        if request.body == INITIALIZE {
            let mut response = held_open(&first_handshake().to_string(), &release);
            response.session_id = Some("sess-1".to_owned());
            Ok(response)
        } else {
            Ok(answer_to(request))
        }
    });

    let out = run_held(
        &format!("{INITIALIZE}\n{LIST}\n"),
        &upstream,
        more,
        r#""id":7"#,
        Some(NOTE),
    );

    assert_eq!(
        out,
        [
            first_handshake(),
            result_for(7),
            serde_json::from_str(NOTE).unwrap()
        ]
    );
    let seen = upstream.seen();
    assert_eq!(sent(&seen[1], "Mcp-Session-Id"), Some("sess-1"));
    assert_eq!(sent(&seen[1], "MCP-Protocol-Version"), Some(FIRST));
}

#[test]
fn a_stream_answering_the_initialized_notification_does_not_hold_up_later_messages() {
    let (more, rest) = mpsc::channel();
    let release = Release::new(Some(rest));
    let upstream = Upstream::new(move |request| {
        if request.body == INITIALIZED {
            Ok(held_open(NOTE, &release))
        } else if request.body == INITIALIZE {
            Ok(opened(1, FIRST))
        } else {
            Ok(answer_to(request))
        }
    });

    let out = run_held(
        &format!("{INITIALIZE}\n{INITIALIZED}\n{LIST}\n"),
        &upstream,
        more,
        r#""id":7"#,
        None,
    );

    assert_eq!(out.len(), 3);
    assert!(out.contains(&result_for(7)), "{out:?}");
}

#[test]
fn a_replayed_handshake_stops_reading_at_its_reply() {
    let (more, rest) = mpsc::channel();
    let release = Release::new(Some(rest));
    let handshakes = AtomicUsize::new(0);
    let upstream = Upstream::new(move |request| {
        if request.body == INITIALIZE {
            if handshakes.fetch_add(1, Ordering::SeqCst) == 0 {
                return Ok(opened(1, FIRST));
            }
            let answer = json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":SECOND}});
            let mut response = held_open(&answer.to_string(), &release);
            response.session_id = Some("sess-2".to_owned());
            Ok(response)
        } else if sent(request, "Mcp-Session-Id") == Some("sess-1") {
            Ok(reply(404, "text/plain", ""))
        } else {
            Ok(answer_to(request))
        }
    });

    let out = run_held(
        &format!("{INITIALIZE}\n{LIST}\n"),
        &upstream,
        more,
        r#""id":7"#,
        None,
    );

    assert_eq!(out, [first_handshake(), result_for(7)]);
    let seen = upstream.seen();
    assert_eq!(sent(&seen[3], "Mcp-Session-Id"), Some("sess-2"));
    assert_eq!(sent(&seen[3], "MCP-Protocol-Version"), Some(SECOND));
}
