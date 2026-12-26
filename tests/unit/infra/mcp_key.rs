//! The one request that checks a key, against loopback servers only.

#![allow(clippy::unwrap_used)]

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::mpsc;

use super::*;

const KEY: &str = "sk-loopback-key";

/// A server that answers one request with `status`, and hands back its text.
fn answering(status: &'static str) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let (seen, request) = mpsc::channel();
    std::thread::spawn(move || {
        let mut stream = listener.accept().unwrap().0;
        // Read whole first: closing on unread bytes resets the connection.
        let mut text = Vec::new();
        let mut chunk = [0u8; 4096];
        while !text.ends_with(b"}") {
            let n = stream.read(&mut chunk).unwrap();
            assert!(n > 0, "the request ended early");
            text.extend_from_slice(chunk.get(..n).unwrap());
        }
        seen.send(String::from_utf8(text).unwrap()).unwrap();
        let head = format!(
            "HTTP/1.1 {status}\r\nLocation: /elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(head.as_bytes()).unwrap();
    });
    (url, request)
}

fn check_within(url: &str, budget: Duration) -> KeyCheck {
    check(url, KEY, &Deadline::after(budget))
}

#[test]
fn a_2xx_accepts_the_key_sent_in_one_initialize() {
    let (url, request) = answering("200 OK");

    assert_eq!(check_within(&url, KEY_CHECK_BUDGET), KeyCheck::Accepted);

    let request = request.recv().unwrap();
    assert!(request.starts_with("POST /mcp "), "{request}");
    assert!(
        request
            .to_lowercase()
            .contains(&format!("authorization: bearer {KEY}")),
        "{request}"
    );
    assert!(request.contains(r#""method":"initialize""#), "{request}");
}

#[rstest::rstest]
#[case("401 Unauthorized", 401)]
#[case("403 Forbidden", 403)]
fn a_401_or_403_refuses_the_key(#[case] status: &'static str, #[case] code: u16) {
    let (url, _request) = answering(status);

    assert_eq!(
        check_within(&url, KEY_CHECK_BUDGET),
        KeyCheck::Refused(code)
    );
}

#[rstest::rstest]
#[case("302 Found")]
#[case("404 Not Found")]
#[case("500 Internal Server Error")]
fn another_answer_leaves_the_key_unchecked(#[case] status: &'static str) {
    let (url, _request) = answering(status);

    let checked = check_within(&url, KEY_CHECK_BUDGET);

    assert_eq!(
        checked,
        KeyCheck::Unchecked(format!("the server answered HTTP {status}"))
    );
}

#[test]
fn no_answer_leaves_the_key_unchecked() {
    // Accepts in its backlog and never answers.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());

    let checked = check_within(&url, Duration::from_millis(300));

    assert_eq!(
        checked,
        KeyCheck::Unchecked("no answer within 300ms".to_owned())
    );
}
