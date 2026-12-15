#![allow(clippy::unwrap_used)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::sync::mpsc;

use super::*;
use crate::test_support::accept_loopback;

const TEST_TIMEOUT: Duration = Duration::from_secs(5);

fn upstream() -> TcpListener {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap()
}

fn request(proxy: &Proxy, path: &str) -> TcpStream {
    let mut client = TcpStream::connect(proxy.local_addr()).unwrap();
    client.set_read_timeout(Some(TEST_TIMEOUT)).unwrap();
    write!(
        client,
        "POST /{TEST_TOKEN}{path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: 2\r\n\r\n{{}}"
    )
    .unwrap();
    client
}

fn accept(upstream: &TcpListener) -> TcpStream {
    let mut socket = accept_loopback(upstream);
    assert_eq!(http::read_request(&mut socket).unwrap().body(), b"{}");
    socket
}

fn read_head(reader: &mut impl BufRead) -> String {
    let mut head = String::new();
    loop {
        let mut line = String::new();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            return head;
        }
        head.push_str(&line);
    }
}

#[test]
fn half_closed_client_receives_each_sse_event_as_it_arrives() {
    let upstream = upstream();
    let (output, captures) = mpsc::channel();
    let proxy = Proxy::start_test(
        Upstream::CodexChatGpt,
        upstream.local_addr().unwrap(),
        move |exchange| output.send(exchange).map_err(io::Error::other),
    )
    .unwrap();
    let client = request(&proxy, "/responses");
    client.shutdown(Shutdown::Write).unwrap();
    let mut client = BufReader::new(client);
    let mut server = accept(&upstream);
    server.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\nb\r\ndata: one\n\n\r\n").unwrap();
    let head = read_head(&mut client);
    assert!(
        head.contains("transfer-encoding: chunked") || head.contains("Transfer-Encoding: chunked")
    );
    let mut first = [0; 16];
    client.read_exact(&mut first).unwrap();
    assert_eq!(&first, b"b\r\ndata: one\n\n\r\n");

    server
        .write_all(b"b\r\ndata: two\n\n\r\n0\r\n\r\n")
        .unwrap();
    let mut rest = String::new();
    client.read_to_string(&mut rest).unwrap();
    assert_eq!(rest, "b\r\ndata: two\n\n\r\n0\r\n\r\n");
    let exchange = captures.recv_timeout(TEST_TIMEOUT).unwrap();
    assert!(exchange.complete);
    assert_eq!(exchange.response, b"data: one\n\ndata: two\n\n");
}

#[test]
fn reset_aborts_idle_upstream_and_saves_a_partial_capture() {
    let upstream = upstream();
    let (output, captures) = mpsc::channel();
    let proxy = Proxy::start_test(
        Upstream::Anthropic,
        upstream.local_addr().unwrap(),
        move |exchange| output.send(exchange).map_err(io::Error::other),
    )
    .unwrap();
    let mut client = BufReader::new(request(&proxy, "/v1/messages"));
    let mut server = accept(&upstream);
    server
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\n\r\nhello")
        .unwrap();
    read_head(&mut client);
    let mut first = [0; 5];
    client.read_exact(&mut first).unwrap();
    assert_eq!(&first, b"hello");
    server.write_all(b"!").unwrap();
    // Closing with unread TCP data sends a reset.
    assert_eq!(client.get_ref().peek(&mut [0]).unwrap(), 1);
    drop(client);
    let exchange = captures.recv_timeout(TEST_TIMEOUT).unwrap();
    assert!(!exchange.complete);
    assert_eq!(exchange.response, b"hello!");
    assert_eq!(server.read(&mut [0]).unwrap(), 0);
}

#[test]
fn counts_and_repeats_still_forward_and_redirects_are_returned() {
    let upstream = upstream();
    let (output, captures) = mpsc::channel();
    let proxy = Proxy::start_test(
        Upstream::Anthropic,
        upstream.local_addr().unwrap(),
        move |exchange| output.send(exchange).map_err(io::Error::other),
    )
    .unwrap();
    for index in 0..23 {
        let path = if index == 0 {
            "/v1/messages/count_tokens"
        } else {
            "/v1/messages"
        };
        let mut client = request(&proxy, path);
        let mut server = accept(&upstream);
        server
            .write_all(b"HTTP/1.1 302 Found\r\nLocation: /another\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 302 Found\r\n"));
        assert!(response.contains("location: /another\r\n"));
    }
    assert_eq!(captures.try_iter().count(), 20);
}

#[test]
fn loop_guard_resets_only_after_the_window_empties() {
    let mut guard = LoopGuard::default();
    let now = Instant::now();
    for index in 0..22 {
        assert_eq!(
            guard.record(now, &Method::POST, "/responses", StatusCode::OK),
            index < 20
        );
    }
    assert!(guard.record(
        now + Duration::from_secs(2),
        &Method::POST,
        "/responses",
        StatusCode::OK
    ));
}

#[test]
fn gzip_response_is_forwarded_decoded_and_reframed() {
    let upstream = upstream();
    let (output, captures) = mpsc::channel();
    let proxy = Proxy::start_test(
        Upstream::CodexApi,
        upstream.local_addr().unwrap(),
        move |exchange| output.send(exchange).map_err(io::Error::other),
    )
    .unwrap();
    let mut client = BufReader::new(request(&proxy, "/v1/responses"));
    let mut server = accept_loopback(&upstream);
    let forwarded = http::read_request(&mut server).unwrap();
    assert_eq!(forwarded.uri().path(), "/v1/responses");
    assert_eq!(
        forwarded.headers().get("accept-encoding").unwrap(),
        "identity"
    );
    // gzip.compress(b"hello", mtime=0)
    let gzip = [
        31, 139, 8, 0, 0, 0, 0, 0, 2, 3, 203, 72, 205, 201, 201, 7, 0, 134, 166, 16, 54, 5, 0, 0, 0,
    ];
    write!(
        server,
        "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
        gzip.len()
    )
    .unwrap();
    server.write_all(&gzip).unwrap();
    let head = read_head(&mut client).to_ascii_lowercase();
    assert!(!head.contains("content-encoding"));
    assert!(!head.contains("content-length"));
    assert!(head.contains("transfer-encoding: chunked"));
    let mut body = String::new();
    client.read_to_string(&mut body).unwrap();
    assert_eq!(body, "5\r\nhello\r\n0\r\n\r\n");
    let exchange = captures.recv_timeout(TEST_TIMEOUT).unwrap();
    assert!(exchange.complete);
    assert_eq!(exchange.response, b"hello");
}

#[test]
fn arbitrary_method_and_unknown_response_encoding_pass_through() {
    let upstream = upstream();
    let (output, captures) = mpsc::channel();
    let proxy = Proxy::start_test(
        Upstream::CodexChatGpt,
        upstream.local_addr().unwrap(),
        move |exchange| output.send(exchange).map_err(io::Error::other),
    )
    .unwrap();
    let mut client = TcpStream::connect(proxy.local_addr()).unwrap();
    client.set_read_timeout(Some(TEST_TIMEOUT)).unwrap();
    client.write_all(b"PROPFIND /test-token/backend-api/codex/other HTTP/1.1\r\nHost: localhost\r\nConnection: x-local\r\nX-Local: omit\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n").unwrap();
    let mut server = accept_loopback(&upstream);
    let forwarded = http::read_request(&mut server).unwrap();
    assert_eq!(forwarded.method(), "PROPFIND");
    assert_eq!(forwarded.uri().path(), "/backend-api/codex/other");
    assert_eq!(forwarded.body(), b"{}");
    assert!(!forwarded.headers().contains_key("x-local"));
    server.write_all(b"HTTP/1.1 200 OK\r\nContent-Encoding: unknown\r\nContent-Length: 4\r\n\r\n\xf0\x00\xff\xee").unwrap();
    let mut reader = BufReader::new(client);
    let head = read_head(&mut reader);
    assert!(head.contains("content-encoding: unknown\r\n"));
    assert!(head.contains("content-length: 4\r\n"));
    let mut body = Vec::new();
    reader.read_to_end(&mut body).unwrap();
    assert_eq!(body, b"\xf0\x00\xff\xee");
    assert!(captures.try_recv().is_err());
}

#[test]
fn websocket_upgrade_is_refused_without_connecting_upstream() {
    let upstream = upstream();
    let proxy = Proxy::start_test(Upstream::Anthropic, upstream.local_addr().unwrap(), |_| {
        Ok(())
    })
    .unwrap();
    let mut client = TcpStream::connect(proxy.local_addr()).unwrap();
    client.set_read_timeout(Some(TEST_TIMEOUT)).unwrap();
    client.write_all(b"GET /v1/messages HTTP/1.1\r\nHost: localhost\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n").unwrap();
    let mut response = String::new();
    client.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 501 Not Implemented\r\n"));
    assert!(response.ends_with("\r\n\r\nNot Implemented\n"));
    upstream.set_nonblocking(true).unwrap();
    assert!(
        upstream
            .accept()
            .is_err_and(|error| error.kind() == io::ErrorKind::WouldBlock)
    );
}

#[test]
fn oversized_requests_are_rejected_on_an_uncaptured_route() {
    let upstream = upstream();
    let proxy = Proxy::start_test(Upstream::Anthropic, upstream.local_addr().unwrap(), |_| {
        Ok(())
    })
    .unwrap();
    let limit = http::MAX_REQUEST_BODY;
    let mut client = TcpStream::connect(proxy.local_addr()).unwrap();
    client.set_read_timeout(Some(TEST_TIMEOUT)).unwrap();
    write!(
        client,
        "POST /other HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nExpect: 100-continue\r\n\r\n",
        limit + 1
    )
    .unwrap();
    assert!(read_head(&mut BufReader::new(client)).starts_with("HTTP/1.1 413 "));

    let mut client = TcpStream::connect(proxy.local_addr()).unwrap();
    client.set_read_timeout(Some(TEST_TIMEOUT)).unwrap();
    let chunk_size = limit / 2;
    write!(
        client,
        "POST /other HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\r\n{chunk_size:x}\r\n",
    )
    .unwrap();
    for next_chunk_size in [chunk_size, 1] {
        io::copy(&mut io::repeat(b'x').take(chunk_size), &mut client).unwrap();
        write!(client, "\r\n{next_chunk_size:x}\r\n").unwrap();
    }
    assert!(read_head(&mut BufReader::new(client)).starts_with("HTTP/1.1 413 "));
    upstream.set_nonblocking(true).unwrap();
    assert!(
        upstream
            .accept()
            .is_err_and(|error| error.kind() == io::ErrorKind::WouldBlock)
    );
}

#[test]
fn response_beyond_capture_limit_still_reaches_the_client() {
    let upstream = upstream();
    let (output, captures) = mpsc::channel();
    let proxy = Proxy::start_test(
        Upstream::Anthropic,
        upstream.local_addr().unwrap(),
        move |exchange| output.send(exchange).map_err(io::Error::other),
    )
    .unwrap();
    let mut client = BufReader::new(request(&proxy, "/v1/messages"));
    let mut server = accept(&upstream);
    let limit = http::MAX_CAPTURE_RESPONSE;
    let sender = thread::spawn(move || {
        write!(
            server,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
            limit + 1
        )
        .unwrap();
        io::copy(&mut io::repeat(b'x').take(limit as u64), &mut server).unwrap();
        server.write_all(b"!").unwrap();
    });
    read_head(&mut client);
    let mut body = Vec::new();
    client.read_to_end(&mut body).unwrap();
    sender.join().unwrap();
    let exchange = captures.recv_timeout(TEST_TIMEOUT).unwrap();
    assert_eq!(body.len(), limit + 1);
    assert_eq!(body.pop(), Some(b'!'));
    assert_eq!(exchange.response, body);
    assert!(!exchange.complete);
}

#[test]
fn request_without_the_token_gets_an_empty_404_and_reaches_no_upstream() {
    let upstream = upstream();
    upstream.set_nonblocking(true).unwrap();
    let (output, captures) = mpsc::channel();
    let proxy = Proxy::start_test(
        Upstream::Anthropic,
        upstream.local_addr().unwrap(),
        move |exchange| output.send(exchange).map_err(io::Error::other),
    )
    .unwrap();
    for path in [
        "/v1/messages",
        "/wrong-token/v1/messages",
        "/test-tokenX/v1/messages",
        "/test-token-extra",
    ] {
        let mut client = TcpStream::connect(proxy.local_addr()).unwrap();
        client.set_read_timeout(Some(TEST_TIMEOUT)).unwrap();
        write!(
            client,
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: 2\r\n\r\n{{}}"
        )
        .unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 404 Not Found\r\n"), "{path}");
        assert!(response.ends_with("\r\n\r\n"), "{path}: {response:?}");
    }
    assert!(upstream.accept().is_err());
    assert!(captures.recv_timeout(Duration::from_millis(200)).is_err());
}

#[test]
fn request_with_the_token_is_forwarded_without_the_prefix() {
    let upstream = upstream();
    let (output, captures) = mpsc::channel();
    let proxy = Proxy::start_test(
        Upstream::Anthropic,
        upstream.local_addr().unwrap(),
        move |exchange| output.send(exchange).map_err(io::Error::other),
    )
    .unwrap();
    let mut client = TcpStream::connect(proxy.local_addr()).unwrap();
    client.set_read_timeout(Some(TEST_TIMEOUT)).unwrap();
    write!(
        client,
        "POST /test-token/v1/messages?beta=true HTTP/1.1\r\nHost: localhost\r\nContent-Length: 2\r\n\r\n{{}}"
    )
    .unwrap();
    let mut server = accept_loopback(&upstream);
    let forwarded = http::read_request(&mut server).unwrap();
    assert_eq!(forwarded.uri().path(), "/v1/messages");
    assert_eq!(forwarded.uri().query(), Some("beta=true"));
    server
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
        .unwrap();
    let mut response = String::new();
    BufReader::new(client)
        .read_to_string(&mut response)
        .unwrap();
    assert!(response.starts_with("HTTP/1.1 200 OK"));
    let exchange = captures.recv_timeout(TEST_TIMEOUT).unwrap();
    assert_eq!(exchange.path, "/v1/messages?beta=true");
    assert!(!format!("{exchange:?}").contains("test-token"));
}

#[test]
fn the_upstream_request_id_header_is_delivered_when_present() {
    for (head, expected) in [("request-id: req_x\r\n", Some("req_x")), ("", None)] {
        let upstream = upstream();
        let (output, captures) = mpsc::channel();
        let proxy = Proxy::start_test(
            Upstream::Anthropic,
            upstream.local_addr().unwrap(),
            move |exchange| output.send(exchange).map_err(io::Error::other),
        )
        .unwrap();
        let mut client = request(&proxy, "/v1/messages");
        let mut server = accept(&upstream);
        server
            .write_all(format!("HTTP/1.1 200 OK\r\n{head}Content-Length: 2\r\n\r\nok").as_bytes())
            .unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        let exchange = captures.recv_timeout(TEST_TIMEOUT).unwrap();
        assert_eq!(exchange.response_request_id.as_deref(), expected);
    }
}
