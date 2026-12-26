#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::Duration;

use super::*;

fn authenticated(mode: AuthMode) -> (Vec<(&'static str, String)>, Option<String>) {
    let mut params = refresh_params("r1", "client", None);
    let header = client_authentication(&mut params, "client", Some("s3cret"), mode);
    (params, header)
}

fn bare_refresh() -> Vec<(&'static str, String)> {
    vec![
        ("grant_type", "refresh_token".to_owned()),
        ("refresh_token", "r1".to_owned()),
        ("client_id", "client".to_owned()),
    ]
}

#[test]
fn a_refresh_without_a_resource_sends_three_fields() {
    assert_eq!(refresh_params("r1", "client", None), bare_refresh());
}

#[test]
fn a_refresh_carries_the_resource_when_there_is_one() {
    let mut expected = bare_refresh();
    expected.push(("resource", "https://x.test/mcp".to_owned()));

    assert_eq!(
        refresh_params("r1", "client", Some("https://x.test/mcp")),
        expected
    );
}

#[test]
fn a_public_client_sends_no_secret() {
    assert_eq!(authenticated(AuthMode::None), (bare_refresh(), None));
}

#[test]
fn client_secret_post_puts_the_secret_in_the_form() {
    let mut expected = bare_refresh();
    expected.push(("client_secret", "s3cret".to_owned()));

    assert_eq!(authenticated(AuthMode::ClientSecretPost), (expected, None));
}

#[test]
fn client_secret_basic_puts_the_secret_in_the_header() {
    use base64::Engine;
    let (params, header) = authenticated(AuthMode::ClientSecretBasic);
    assert_eq!(params, bare_refresh());
    // Decoded rather than a literal header, so secret scanners do not flag the fixture.
    let encoded = header.unwrap();
    let encoded = encoded.strip_prefix("Basic ").unwrap();
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .unwrap();
    assert_eq!(decoded, b"client:s3cret");
}

#[test]
fn auth_mode_is_stored_in_kebab_case() {
    for (mode, text) in [
        (AuthMode::None, r#""none""#),
        (AuthMode::ClientSecretPost, r#""client-secret-post""#),
        (AuthMode::ClientSecretBasic, r#""client-secret-basic""#),
    ] {
        assert_eq!(serde_json::to_string(&mode).unwrap(), text);
        assert_eq!(serde_json::from_str::<AuthMode>(text).unwrap(), mode);
    }
}

#[test]
fn a_token_endpoint_that_never_answers_fails_within_the_timeout() {
    // The kernel completes the connection from the backlog; nothing replies.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/token", listener.local_addr().unwrap());
    // The request runs apart, so a lost timeout fails the test instead of hanging it.
    let (done, result) = mpsc::channel();
    std::thread::spawn(move || {
        done.send(request_tokens(
            (
                "oauth.refresh_tokens",
                "oauth.refresh_tokens_http",
                REFRESH_REJECTED,
                "oauth.refresh_tokens_parse",
            ),
            &endpoint,
            refresh_params("r1", "client", None),
            "client",
            None,
            AuthMode::None,
            Duration::from_millis(200),
        ))
    });

    let failure = result
        .recv_timeout(Duration::from_secs(10))
        .expect("the request outlived its timeout")
        .unwrap_err();

    assert_eq!(failure.code, "oauth.refresh_tokens");
}

const INVALID_GRANT: &str = r#"{"error":"invalid_grant"}"#;

/// A token endpoint that answers one request with `status` and `body`.
fn answering(status: &'static str, body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/token", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut request = BufReader::new(listener.accept().unwrap().0);
        // Read whole first: closing on unread bytes resets the connection.
        let mut length = 0;
        let mut line = String::new();
        while request.read_line(&mut line).unwrap() > 2 {
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
            line.clear();
        }
        request.read_exact(&mut vec![0; length]).unwrap();
        write!(
            request.get_mut(),
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });
    endpoint
}

#[test]
fn only_a_400_or_a_401_says_the_grant_is_refused() {
    for (status, code) in [
        ("400 Bad Request", REFRESH_REJECTED),
        ("401 Unauthorized", REFRESH_REJECTED),
        ("429 Too Many Requests", "oauth.refresh_tokens_http"),
        ("503 Service Unavailable", "oauth.refresh_tokens_http"),
    ] {
        let endpoint = answering(status, INVALID_GRANT);

        let failure =
            refresh_tokens(&endpoint, "r1", "client", None, AuthMode::None, None).unwrap_err();

        assert_eq!(failure.code, code, "{status}");
    }
}

#[test]
fn a_malformed_refresh_response_is_coded_as_a_refresh_and_quotes_no_value() {
    // A value of the wrong type: serde's message would quote it.
    let endpoint = answering(
        "200 OK",
        r#"{"access_token":"at","expires_in":"sk-secret-value"}"#,
    );

    let failure =
        refresh_tokens(&endpoint, "r1", "client", None, AuthMode::None, None).unwrap_err();

    assert_eq!(failure.code, "oauth.refresh_tokens_parse");
    let rendered = format!("{failure:?}");
    assert!(!rendered.contains("sk-secret-value"), "{rendered}");
    assert!(rendered.contains("line 1 column"), "{rendered}");
}

/// A secret a server might put anywhere in an error body.
const LEAKY_ERROR: &str = r#"{"error":"sk-fake-secret","error_description":"sk-fake-secret","message":"sk-fake-secret","sk-fake-secret":1}"#;

#[test]
fn a_refused_token_request_quotes_nothing_of_the_response_but_a_standard_code() {
    for (body, code) in [
        (LEAKY_ERROR, "unknown_error"),
        (
            r#"{"error":"invalid_grant","error_description":"sk-fake-secret"}"#,
            "invalid_grant",
        ),
    ] {
        let endpoint = answering("400 Bad Request", body);

        let failure =
            refresh_tokens(&endpoint, "r1", "client", None, AuthMode::None, None).unwrap_err();

        let rendered = format!("{failure:?}");
        assert!(!rendered.contains("sk-fake-secret"), "{rendered}");
        assert!(
            failure.what.ends_with(&format!("400 Bad Request: {code}")),
            "{}",
            failure.what
        );
    }
}

#[test]
fn a_token_request_follows_no_redirect() {
    let endpoint = answering("302 Found\r\nLocation: /elsewhere", "");

    let failure =
        refresh_tokens(&endpoint, "r1", "client", None, AuthMode::None, None).unwrap_err();

    assert_eq!(failure.code, "oauth.refresh_tokens_http");
    assert!(failure.what.contains("302"), "{}", failure.what);
}
