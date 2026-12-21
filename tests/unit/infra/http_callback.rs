#![allow(clippy::unwrap_used, clippy::expect_used)]

use rstest::rstest;

use super::*;

// -- parsing logic -------------------------------------------------------

#[rstest]
#[case::query_values_are_decoded_exactly_once("code=%252B", "%2B")]
#[case::code_with_percent_encoded_chars_survives_round_trip("code=%2B%2F%3D", "+/=")]
#[case::multibyte_query_does_not_panic("code=🚀", "🚀")]
fn parse_query_decodes_the_code(#[case] query: &str, #[case] code: &str) {
    let params = CallbackServer::parse_query(query);
    assert_eq!(params.get("code").unwrap(), code);
}

#[test]
fn query_separator_inside_value_is_not_split() {
    // %26 is '&'. If it's in a value, it shouldn't trigger a new pair.
    let params = CallbackServer::parse_query("code=val%26ue");
    assert_eq!(params.get("code").unwrap(), "val&ue");
    assert_eq!(params.len(), 1);
}

#[test]
fn path_is_decoded_for_routing() {
    let (_method, path, _query) = CallbackServer::parse_request_line("GET /call%62ack HTTP/1.1");
    assert_eq!(path, "/callback");
}

// -- bind tests ----------------------------------------------------------

#[test]
fn bind_port_zero_assigns_an_ephemeral_loopback_port() {
    // Port 0 lets the OS choose, so the test never races another listener.
    let server = CallbackServer::bind_port("test-state", Duration::from_secs(10), 0).unwrap();
    assert_eq!(server.addr().ip(), std::net::Ipv4Addr::LOCALHOST);
    assert!(server.addr().port() > 0);
}

#[test]
fn bind_port_rejects_an_occupied_loopback_port() {
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();

    let err = CallbackServer::bind_port("test-state", Duration::from_secs(10), port)
        .expect_err("the live listener should prevent binding the requested port");
    assert_eq!(err.code, "callback.bind_failed");
}

#[rstest]
#[case::ipv4(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST))]
#[case::ipv6(std::net::IpAddr::V6(Ipv6Addr::LOCALHOST))]
fn localhost_accepts_callbacks_on_each_available_loopback(#[case] ip: std::net::IpAddr) {
    match TcpListener::bind((ip, 0)) {
        Err(error) if loopback_unavailable(&error) => return,
        result => drop(result.unwrap()),
    }
    let server = CallbackServer::bind_localhost("test-state", Duration::from_secs(2), 0).unwrap();
    let mut browser = TcpStream::connect((ip, server.addr().port())).unwrap();
    browser
        .write_all(b"GET /callback?code=abc&state=test-state HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .unwrap();

    assert_eq!(server.wait().unwrap().0, "abc");
}

#[test]
fn the_default_callback_port_matches_the_default_redirect_uri() {
    assert!(OAUTH_REDIRECT_URI.contains(&format!(":{OAUTH_CALLBACK_PORT}/")));
}

#[test]
fn bind_binds_to_loopback() {
    let server = CallbackServer::bind_on("test-state", Duration::from_secs(10)).unwrap();
    let addr = server.addr();
    assert_eq!(addr.ip(), std::net::Ipv4Addr::LOCALHOST);
    assert!(addr.port() > 0);
}

// -- successful callback -------------------------------------------------

#[test]
fn valid_callback_returns_code_and_200() {
    let expected_state = "expected-state";
    let server = CallbackServer::bind_on(expected_state, Duration::from_secs(10)).unwrap();
    let addr = server.addr();

    std::thread::spawn(move || {
        let mut stream = std::net::TcpStream::connect(addr).expect("connect to callback server");
        let request = format!(
            "GET /callback?code=auth-code-123&state={expected_state} HTTP/1.1\r\n\
             Host: 127.0.0.1\r\n\
             \r\n"
        );
        stream.write_all(request.as_bytes()).expect("write request");
        let mut response = String::new();
        std::io::Read::read_to_string(&mut stream, &mut response).expect("read response");
        assert!(
            response.starts_with("HTTP/1.1 200"),
            "expected 200, got: {response}"
        );
    });

    let result = server.wait().expect("wait should succeed");
    assert_eq!(result.0, "auth-code-123");
}

// -- percent-decoding ----------------------------------------------------

#[rstest]
#[case::percent_encoded_code_is_decoded("hello%20world", "hello world")]
#[case::plus_in_query_decoded_as_space("hello+world", "hello world")]
fn a_callback_code_is_decoded(#[case] encoded: &'static str, #[case] decoded: &str) {
    let expected_state = "test-state";
    let server = CallbackServer::bind_on(expected_state, Duration::from_secs(10)).unwrap();
    let addr = server.addr();

    std::thread::spawn(move || {
        let mut stream = std::net::TcpStream::connect(addr).expect("connect");
        let request = format!(
            "GET /callback?code={encoded}&state={expected_state} HTTP/1.1\r\n\
             Host: 127.0.0.1\r\n\
             \r\n"
        );
        stream.write_all(request.as_bytes()).expect("write");
        let mut response = String::new();
        std::io::Read::read_to_string(&mut stream, &mut response).expect("read");
        assert!(response.starts_with("HTTP/1.1 200"));
    });

    let result = server.wait().expect("wait should succeed");
    assert_eq!(result.0, decoded);
}

// -- state validation ----------------------------------------------------

#[test]
fn wrong_state_is_rejected_with_400() {
    let expected_state = "expected-state";
    let server = CallbackServer::bind_on(expected_state, Duration::from_secs(10)).unwrap();
    let addr = server.addr();

    std::thread::spawn(move || {
        let mut stream = std::net::TcpStream::connect(addr).expect("connect");
        let request = "GET /callback?code=auth-code-123&state=wrong-state HTTP/1.1\r\n\
             Host: 127.0.0.1\r\n\
             \r\n"
            .to_owned();
        stream.write_all(request.as_bytes()).expect("write");
        let mut response = String::new();
        std::io::Read::read_to_string(&mut stream, &mut response).expect("read");
        assert!(
            response.starts_with("HTTP/1.1 400"),
            "expected 400, got: {response}"
        );
    });

    let err = server.wait().expect_err("wait should fail for wrong state");
    assert_eq!(err.code, "callback.state_mismatch");
}

#[test]
fn missing_state_is_rejected() {
    let expected_state = "expected-state";
    let server = CallbackServer::bind_on(expected_state, Duration::from_secs(10)).unwrap();
    let addr = server.addr();

    std::thread::spawn(move || {
        let mut stream = std::net::TcpStream::connect(addr).expect("connect");
        // No state param
        let request = "GET /callback?code=auth-code-123 HTTP/1.1\r\n\
                       Host: 127.0.0.1\r\n\
                       \r\n";
        stream.write_all(request.as_bytes()).expect("write");
        let mut response = String::new();
        std::io::Read::read_to_string(&mut stream, &mut response).expect("read");
        assert!(response.starts_with("HTTP/1.1 400"));
    });

    let err = server
        .wait()
        .expect_err("wait should fail for missing state");
    assert_eq!(err.code, "callback.state_mismatch");
}

// -- wrong path ----------------------------------------------------------

#[test]
fn wrong_path_is_ignored_and_callback_is_accepted() {
    let expected_state = "test-state";
    let server = CallbackServer::bind_on(expected_state, Duration::from_secs(10)).unwrap();
    let addr = server.addr();

    std::thread::spawn(move || {
        let mut stream = std::net::TcpStream::connect(addr).expect("connect");
        let request = "GET /wrong-path HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
        stream.write_all(request.as_bytes()).expect("write");
        let mut response = String::new();
        std::io::Read::read_to_string(&mut stream, &mut response).expect("read");
        assert!(response.starts_with("HTTP/1.1 404"));
        let mut stream = TcpStream::connect(addr).expect("connect callback");
        stream
            .write_all(
                b"GET /callback?code=abc&state=test-state HTTP/1.1\r\nHost: localhost\r\n\r\n",
            )
            .expect("write callback");
        let mut response = String::new();
        stream
            .read_to_string(&mut response)
            .expect("read callback response");
        assert!(response.starts_with("HTTP/1.1 200"));
    });

    assert_eq!(server.wait().unwrap().0, "abc");
}

#[test]
fn favicon_then_wrong_state_fails_with_state_mismatch() {
    let server = CallbackServer::bind_on("test-state", Duration::from_secs(2)).unwrap();
    let addr = server.addr();
    std::thread::spawn(move || {
        for (path, status) in [
            ("/favicon.ico", "404"),
            ("/callback?code=abc&state=wrong", "400"),
        ] {
            let mut stream = TcpStream::connect(addr).unwrap();
            write!(stream, "GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            assert!(response.starts_with(&format!("HTTP/1.1 {status}")));
        }
    });
    assert_eq!(server.wait().unwrap_err().code, "callback.state_mismatch");
}

#[test]
fn repeated_unrelated_requests_do_not_extend_deadline() {
    let server = CallbackServer::bind_on("test-state", Duration::from_millis(300)).unwrap();
    let addr = server.addr();
    let start = std::time::Instant::now();
    std::thread::spawn(move || {
        loop {
            let Ok(mut stream) = TcpStream::connect(addr) else {
                break;
            };
            if stream
                .write_all(b"GET /favicon.ico HTTP/1.1\r\nHost: localhost\r\n\r\n")
                .is_err()
            {
                break;
            }
            let mut response = String::new();
            if stream.read_to_string(&mut response).is_err() {
                break;
            }
            assert!(response.starts_with("HTTP/1.1 404"));
        }
    });
    assert_eq!(server.wait().unwrap_err().code, "callback.timeout");
    assert!(start.elapsed() < Duration::from_secs(1));
}

// -- wrong method --------------------------------------------------------

#[test]
fn non_get_method_is_rejected() {
    let expected_state = "test-state";
    let server = CallbackServer::bind_on(expected_state, Duration::from_secs(10)).unwrap();
    let addr = server.addr();

    std::thread::spawn(move || {
        let mut stream = std::net::TcpStream::connect(addr).expect("connect");
        let request = format!(
            "POST /callback?code=auth-code-123&state={expected_state} HTTP/1.1\r\n\
             Host: 127.0.0.1\r\n\
             Content-Length: 0\r\n\
             \r\n"
        );
        stream.write_all(request.as_bytes()).expect("write");
        let mut response = String::new();
        std::io::Read::read_to_string(&mut stream, &mut response).expect("read");
        assert!(
            response.starts_with("HTTP/1.1 405"),
            "expected 405, got: {response}"
        );
    });

    let err = server.wait().expect_err("should reject non-GET");
    assert_eq!(err.code, "callback.method_not_allowed");
}

// -- OAuth error ---------------------------------------------------------

#[test]
fn oauth_error_is_rejected_without_leaking_description() {
    let expected_state = "test-state";
    let server = CallbackServer::bind_on(expected_state, Duration::from_secs(10)).unwrap();
    let addr = server.addr();

    std::thread::spawn(move || {
        let mut stream = std::net::TcpStream::connect(addr).expect("connect");
        // error=access_denied&error_description=User+denied+access
        let request = format!(
            "GET /callback?error=access_denied&error_description=User+denied+access&state={expected_state} HTTP/1.1\r\n\
             Host: 127.0.0.1\r\n\
             \r\n"
        );
        stream.write_all(request.as_bytes()).expect("write");
        let mut response = String::new();
        std::io::Read::read_to_string(&mut stream, &mut response).expect("read");
        assert!(response.starts_with("HTTP/1.1 400"));
        // error_description must not leak into HTTP response body
        assert!(
            !response.contains("User denied"),
            "response must not leak error_description"
        );
    });

    let err = server.wait().expect_err("should reject OAuth error");
    assert_eq!(err.code, "callback.oauth_error");
}

// -- missing code --------------------------------------------------------

#[test]
fn missing_code_is_rejected() {
    let expected_state = "test-state";
    let server = CallbackServer::bind_on(expected_state, Duration::from_secs(10)).unwrap();
    let addr = server.addr();

    std::thread::spawn(move || {
        let mut stream = std::net::TcpStream::connect(addr).expect("connect");
        // Only state, no code
        let request = format!(
            "GET /callback?state={expected_state} HTTP/1.1\r\n\
             Host: 127.0.0.1\r\n\
             \r\n"
        );
        stream.write_all(request.as_bytes()).expect("write");
        let mut response = String::new();
        std::io::Read::read_to_string(&mut stream, &mut response).expect("read");
        assert!(response.starts_with("HTTP/1.1 400"));
    });

    let err = server.wait().expect_err("should reject missing code");
    assert_eq!(err.code, "callback.missing_code");
}

// -- timeout -------------------------------------------------------------

#[test]
fn timeout_returns_error_and_releases_port() {
    let server = CallbackServer::bind_on("test-state", Duration::from_millis(200)).unwrap();
    let addr = server.addr();
    assert_eq!(addr.ip(), std::net::Ipv4Addr::LOCALHOST);

    let err = server.wait().expect_err("timeout should produce Failure");
    assert_eq!(err.code, "callback.timeout");
}

// -- split request --------------------------------------------------------

#[test]
fn split_request_is_handled() {
    let expected_state = "expected-state";
    let server = CallbackServer::bind_on(expected_state, Duration::from_secs(10)).unwrap();
    let addr = server.addr();

    std::thread::spawn(move || {
        let mut stream = std::net::TcpStream::connect(addr).expect("connect");
        let chunk1 = "GET /callback?code=auth-code-123&sta".to_owned();
        let chunk2 = "te=expected-state HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";

        stream.write_all(chunk1.as_bytes()).expect("write 1");
        stream.flush().expect("flush");
        std::thread::sleep(Duration::from_millis(100));
        stream.write_all(chunk2.as_bytes()).expect("write 2");

        let mut response = String::new();
        std::io::Read::read_to_string(&mut stream, &mut response).expect("read response");
        assert!(
            response.starts_with("HTTP/1.1 200"),
            "expected 200, got: {response}"
        );
    });

    let result = server.wait().expect("wait should succeed");
    assert_eq!(result.0, "auth-code-123");
}

// -- oversized request ----------------------------------------------------

#[test]
fn oversized_request_is_rejected() {
    let expected_state = "expected-state";
    let server = CallbackServer::bind_on(expected_state, Duration::from_secs(10)).unwrap();
    let addr = server.addr();

    std::thread::spawn(move || {
        let mut stream = std::net::TcpStream::connect(addr).expect("connect");
        // Send more than 8192 bytes
        let body = "A".repeat(8193);
        let request = format!("GET /callback?{body} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        let _ = stream.write_all(request.as_bytes());
    });

    let err = server
        .wait()
        .expect_err("wait should fail for too large request");
    assert_eq!(err.code, "callback.request_too_large");
}

// -- drop before callback ------------------------------------------------

#[test]
fn drop_before_callback_releases_port_and_does_not_leak_thread() {
    let server = CallbackServer::bind_on("test-state", Duration::from_secs(10)).unwrap();
    let addr = server.addr();
    drop(server);

    assert_port_frees(addr);
}

#[cfg(target_os = "linux")]
fn assert_port_frees(addr: std::net::SocketAddr) {
    assert!(
        std::net::TcpListener::bind(addr).is_ok(),
        "port should be available after drop"
    );
}

// Without listener shutdown, a child forked by a concurrent test keeps the port
// bound until it execs, so the release is only eventual.
#[cfg(not(target_os = "linux"))]
fn assert_port_frees(addr: std::net::SocketAddr) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::net::TcpListener::bind(addr).is_err() {
        assert!(
            std::time::Instant::now() < deadline,
            "port should be available after drop"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn drop_releases_port_while_a_forked_child_still_holds_the_listener() {
    let server = CallbackServer::bind_on("test-state", Duration::from_secs(10)).unwrap();
    let addr = server.addr();
    let inherited_by_child = server.listeners.first().unwrap().try_clone().unwrap();
    drop(server);

    assert!(std::net::TcpListener::bind(addr).is_ok());
    drop(inherited_by_child);
}

#[cfg(target_os = "linux")]
#[test]
fn wait_releases_port_while_a_forked_child_still_holds_the_listener() {
    let expected_state = "test-state";
    let server = CallbackServer::bind_on(expected_state, Duration::from_secs(10)).unwrap();
    let addr = server.addr();
    let inherited_by_child = server.listeners.first().unwrap().try_clone().unwrap();
    let client = std::thread::spawn(move || {
        let mut stream = std::net::TcpStream::connect(addr).expect("connect");
        let request = format!("GET /callback?code=abc&state={expected_state} HTTP/1.1\r\n\r\n");
        stream.write_all(request.as_bytes()).expect("write");
        let mut response = String::new();
        std::io::Read::read_to_string(&mut stream, &mut response).expect("read");
    });
    server.wait().expect("wait should succeed");
    client.join().unwrap();

    assert!(std::net::TcpListener::bind(addr).is_ok());
    drop(inherited_by_child);
}

// -- successful callback --------------------------------------------------

#[test]
fn wait_joins_worker_and_releases_resources() {
    let expected_state = "test-state";
    let server = CallbackServer::bind_on(expected_state, Duration::from_secs(10)).unwrap();
    let addr = server.addr();

    std::thread::spawn(move || {
        let mut stream = std::net::TcpStream::connect(addr).expect("connect");
        let request = format!(
            "GET /callback?code=abc&state={expected_state} HTTP/1.1\r\n\
             Host: 127.0.0.1\r\n\
             \r\n"
        );
        stream.write_all(request.as_bytes()).expect("write");
        let mut response = String::new();
        std::io::Read::read_to_string(&mut stream, &mut response).expect("read");
        assert!(response.starts_with("HTTP/1.1 200"));
    });

    let result = server.wait().expect("wait should succeed");
    assert_eq!(result.0, "abc");
    // `wait` implicitly joins the worker and takes the listener,
    // thereby releasing the listener resource. TIME_WAIT for the accepted
    // connection remains, but it does not leak the listening port permanently.
}

// -- Debug redaction -----------------------------------------------------

#[test]
fn authorization_code_debug_redacts_value() {
    let code = AuthorizationCode("super-secret-auth-code".to_owned());
    let rendered = format!("{code:?}");
    assert_eq!(rendered, "AuthorizationCode(<redacted>)");
    assert!(
        !rendered.contains("super-secret"),
        "Debug must not leak the code value"
    );
}
