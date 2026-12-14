#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::BufReader;

use super::*;
use crate::action::mcp::proxy::{TokenSource, serve};
use crate::infra::mcp_upstream::{McpUpstream, UpstreamResponse};

const SHORT: Duration = Duration::from_millis(100);

/// `wait`, run apart, so one that never returns fails the test instead of hanging it.
fn waited(events: Receiver<Event>) -> Result<(), Failure> {
    let (done, result) = mpsc::channel();
    std::thread::spawn(move || done.send(wait(&events, SHORT)));
    result
        .recv_timeout(Duration::from_secs(5))
        .expect("the proxy outlived its grace period")
}

fn loop_failed() -> Event {
    Event::Served(Err(Failure::failed("mcp_proxy.read_failed", "broken")))
}

fn ended(events: &Receiver<Event>) -> bool {
    matches!(
        events.recv_timeout(Duration::from_secs(5)),
        Ok(Event::InputEnded)
    )
}

#[test]
fn every_byte_is_passed_on_and_the_end_is_reported() {
    let text = "a line\n".repeat(3000);
    let (events, received) = mpsc::channel();
    let mut input = watch(Cursor::new(text.clone().into_bytes()), events);

    let mut read = String::new();
    input.read_to_string(&mut read).unwrap();

    assert_eq!(read, text);
    assert!(ended(&received));
}

struct Broken;

impl Read for Broken {
    fn read(&mut self, _buffer: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("broken pipe"))
    }
}

#[test]
fn a_read_error_reaches_the_loop_and_ends_the_input() {
    let (events, received) = mpsc::channel();

    let error = watch(Broken, events)
        .read_to_end(&mut Vec::new())
        .unwrap_err();

    assert_eq!(error.to_string(), "broken pipe");
    assert!(ended(&received));
}

#[test]
fn the_loops_result_is_returned_when_it_finishes_first() {
    let (events, received) = mpsc::channel();
    events.send(loop_failed()).unwrap();

    assert_eq!(waited(received).unwrap_err().code, "mcp_proxy.read_failed");
}

#[test]
fn the_loops_result_is_returned_when_it_finishes_within_the_grace_period() {
    let (events, received) = mpsc::channel();
    events.send(Event::InputEnded).unwrap();
    events.send(loop_failed()).unwrap();

    assert_eq!(waited(received).unwrap_err().code, "mcp_proxy.read_failed");
}

#[test]
fn a_loop_still_waiting_after_the_grace_period_does_not_keep_the_proxy_alive() {
    let (events, received) = mpsc::channel();
    events.send(Event::InputEnded).unwrap();

    waited(received).unwrap();
    // `events` lives until here: the loop never reported.
    drop(events);
}

#[test]
fn a_loop_that_dies_without_a_result_is_a_failure() {
    let (events, received) = mpsc::channel::<Event>();
    events.send(Event::InputEnded).unwrap();
    drop(events);

    assert_eq!(waited(received).unwrap_err().code, "mcp_proxy.stopped");
}

struct Silent;

impl McpUpstream for Silent {
    fn post(&self, _: &[(String, String)], _: &str) -> Result<UpstreamResponse, Failure> {
        loop {
            std::thread::park();
        }
    }
}

struct Token;

impl TokenSource for Token {
    fn token(&self, _: Option<&str>) -> Result<Option<String>, Failure> {
        Ok(Some("at-1".to_owned()))
    }
}

#[test]
fn stdin_closing_while_a_handshake_is_unanswered_ends_the_proxy() {
    let line = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\"}\n";
    let (events, received) = mpsc::channel();
    let input = BufReader::new(watch(Cursor::new(line), events.clone()));
    std::thread::spawn(move || {
        let served = serve(input, std::io::sink(), &Silent, &Token, "linear");
        let _ = events.send(Event::Served(served));
    });

    waited(received).unwrap();
}

#[test]
fn the_grace_period_leaves_room_to_exit_within_five_seconds() {
    assert!(GRACE <= Duration::from_millis(4500), "{GRACE:?}");
}
