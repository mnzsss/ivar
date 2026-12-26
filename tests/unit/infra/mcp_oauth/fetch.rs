//! The time limit of discovery, and where a metadata request may go.

#![allow(clippy::unwrap_used)]

use std::io::Write as _;
use std::net::TcpListener;

use super::super::{discover_oauth_endpoints, discover_unchallenged_endpoints};
use super::*;

const BUDGET: Duration = Duration::from_millis(300);
const SLACK: Duration = Duration::from_secs(1);

/// A listener that accepts, in its backlog, and never answers.
fn silent() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    (listener, url)
}

fn assert_gave_up(started: Instant, failure: &Failure) {
    let elapsed = started.elapsed();
    assert!(elapsed <= BUDGET + SLACK, "{elapsed:?}");
    assert!(
        failure.what.ends_with("no answer within 300ms"),
        "{}",
        failure.what
    );
}

#[test]
fn discovery_gives_up_on_a_server_that_does_not_answer() {
    let (_listener, url) = silent();
    let started = Instant::now();

    let failure = discover_oauth_endpoints(&url, &Deadline::after(BUDGET)).unwrap_err();

    assert_gave_up(started, &failure);
    assert_eq!(failure.code, "mcp_oauth.discover_server");
}

#[test]
fn the_time_limit_covers_every_request_together() {
    let (listener, url) = silent();
    let deadline = Deadline::after(BUDGET);
    let started = Instant::now();

    // Two well-known locations, then the same deadline again.
    let first = discover_unchallenged_endpoints(&url, &deadline).unwrap_err();
    let second = discover_unchallenged_endpoints(&url, &deadline).unwrap_err();

    assert_gave_up(started, &first);
    assert_gave_up(started, &second);
    // Only the first request started: none does after the deadline.
    listener.set_nonblocking(true).unwrap();
    assert!(listener.accept().is_ok());
    assert!(listener.accept().is_err());
}

#[test]
fn a_server_sending_a_byte_at_a_time_is_left_at_the_deadline() {
    let (listener, url) = silent();
    std::thread::spawn(move || {
        let mut stream = listener.accept().unwrap().0;
        let head = b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n";
        stream.write_all(head).unwrap();
        while stream.write_all(b" ").is_ok() {
            std::thread::sleep(Duration::from_millis(100));
        }
    });
    let started = Instant::now();

    let failure = get_ok(&url, &url, &Deadline::after(BUDGET)).unwrap_err();

    assert_gave_up(started, &failure);
}

#[test]
fn an_https_server_asks_no_http_address_for_metadata() {
    let (listener, url) = silent();

    let failure = get_ok(
        "https://mcp.example.com",
        &url,
        &Deadline::after(DISCOVERY_BUDGET),
    )
    .unwrap_err();

    assert_eq!(failure.code, "mcp_oauth.discover_metadata");
    listener.set_nonblocking(true).unwrap();
    assert!(listener.accept().is_err(), "nothing was sent");
}

/// A server that answers one request with a redirect to itself, and no other.
fn redirecting() -> String {
    let (listener, url) = silent();
    std::thread::spawn(move || {
        let mut stream = listener.accept().unwrap().0;
        // Read whole first: closing on unread bytes resets the connection.
        let mut request = Vec::new();
        let mut chunk = [0u8; 4096];
        while !request.ends_with(b"}") {
            let n = std::io::Read::read(&mut stream, &mut chunk).unwrap();
            assert!(n > 0, "the request ended early");
            request.extend_from_slice(chunk.get(..n).unwrap());
        }
        let head =
            b"HTTP/1.1 302 Found\r\nLocation: /elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        stream.write_all(head).unwrap();
    });
    url
}

#[test]
fn initialize_follows_no_redirect() {
    let failure =
        discover_oauth_endpoints(&redirecting(), &Deadline::after(DISCOVERY_BUDGET)).unwrap_err();

    assert_eq!(failure.code, "mcp_oauth.discover_unexpected_status");
}

#[test]
fn a_registration_follows_no_redirect() {
    let failure =
        super::super::register_client(&redirecting(), "http://127.0.0.1:1/cb", "ivar").unwrap_err();

    assert_eq!(failure.code, "mcp_oauth.register_client_http");
}
