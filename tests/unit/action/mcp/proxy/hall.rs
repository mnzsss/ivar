#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::action::mcp::proxy::serve;
use crate::infra::oauth::AuthMode;
use crate::test_support::seeded_hall;

const URL: &str = "https://mcp.linear.invalid/mcp";

#[test]
fn a_token_with_no_expiry_serves_until_the_server_rejects_it() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let token = McpToken {
        server_url: URL.to_owned(),
        token_endpoint: "https://auth.linear.invalid/token".to_owned(),
        resource: None,
        client_id: "cid".to_owned(),
        client_secret: None,
        auth_mode: AuthMode::None,
        access_token: "at-1".to_owned(),
        refresh_token: None,
        expires_at: None,
        account_label: None,
        login_id: None,
    };
    mcp_tokens::write(&layout, "linear", &token).unwrap();
    let source = HallTokens {
        layout: &layout,
        server: "linear",
        url: URL,
        login: true,
    };

    assert_eq!(source.token(None).unwrap().as_deref(), Some("at-1"));

    // Before the rejection: after it, the token is withheld from any URL.
    let moved = HallTokens {
        url: "https://mcp.elsewhere.invalid/mcp",
        ..source
    };
    assert_eq!(moved.token(None).unwrap(), None);

    assert_eq!(source.token(Some("at-1")).unwrap(), None);
    // The rejection is stored, so the next request does not send it again.
    assert_eq!(source.token(None).unwrap(), None);
}

#[test]
fn a_hall_with_no_login_has_no_token() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let source = HallTokens {
        layout: &layout,
        server: "linear",
        url: URL,
        login: true,
    };

    assert_eq!(source.token(None).unwrap(), None);
}

/// One HTTP exchange on a local port: answers `response` and hands back the request.
fn one_shot_server(response: &'static str) -> (String, std::thread::JoinHandle<String>) {
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let n = stream.read(&mut chunk).unwrap();
            if n == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&request);
            let Some(head_end) = text.find("\r\n\r\n") else {
                continue;
            };
            let length = text[..head_end]
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|value| value.trim().parse::<usize>().unwrap())
                })
                .unwrap_or(0);
            if request.len() >= head_end + 4 + length {
                break;
            }
        }
        stream.write_all(response.as_bytes()).unwrap();
        String::from_utf8_lossy(&request).into_owned()
    });
    (url, handle)
}

#[test]
fn an_open_http_server_is_relayed_without_an_authorization_header() {
    let (url, request) = one_shot_server(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 36\r\n\r\n{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}",
    );
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let tokens = HallTokens {
        layout: &layout,
        server: "open",
        url: &url,
        login: false,
    };
    let upstream = HttpUpstream::new(&url);
    let mut out = Vec::new();

    serve(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n".as_bytes(),
        &mut out,
        &upstream,
        &tokens,
        "open",
    )
    .unwrap();

    let sent = request.join().unwrap();
    assert!(
        !sent.to_ascii_lowercase().contains("authorization:"),
        "{sent}"
    );
    assert!(String::from_utf8(out).unwrap().contains("\"id\":1"));
}

#[test]
fn a_stored_token_address_that_is_not_allowed_receives_nothing() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let token = McpToken {
        server_url: URL.to_owned(),
        token_endpoint: format!("http://{}/token", listener.local_addr().unwrap()),
        resource: None,
        client_id: "cid".to_owned(),
        client_secret: None,
        auth_mode: AuthMode::None,
        access_token: "at-1".to_owned(),
        refresh_token: Some("rt-1".to_owned()),
        expires_at: Some(0.0),
        account_label: None,
        login_id: None,
    };
    mcp_tokens::write(&layout, "linear", &token).unwrap();
    let source = HallTokens {
        layout: &layout,
        server: "linear",
        url: URL,
        login: true,
    };

    let failure = source.token(None).unwrap_err();

    assert_eq!(failure.code, "mcp_oauth.endpoint_refused");
    listener.set_nonblocking(true).unwrap();
    assert!(listener.accept().is_err(), "nothing was sent");
    let kept = mcp_tokens::read(&layout, "linear").unwrap().unwrap();
    assert_eq!(kept.refresh_token.as_deref(), Some("rt-1"));

    let mut out = Vec::new();
    serve(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n".as_bytes(),
        &mut out,
        &HttpUpstream::new(URL),
        &source,
        "linear",
    )
    .unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("run `ivar mcp auth linear --force`"), "{out}");
}
