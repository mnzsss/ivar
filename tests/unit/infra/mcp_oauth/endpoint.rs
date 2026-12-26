//! Which addresses a login accepts.

#![allow(clippy::unwrap_used)]

use std::cell::RefCell;

use super::super::{OAuthEndpoints, endpoints_from_challenge};
use super::*;

const HTTPS: &str = "https://mcp.example.com/v1";
const HTTP: &str = "http://127.0.0.1:8080/mcp";

#[test]
fn an_https_server_takes_https_addresses_only() {
    assert!(is_allowed(HTTPS, "https://auth.example.com/authorize?x=1"));
    assert!(is_allowed(HTTPS, "HTTPS://[::1]:8443/token"));
    for url in [
        "http://auth.example.com/authorize",
        "file:///System/Applications/Calculator.app",
        "file://host/etc/passwd",
        "javascript:alert(1)",
        "javascript://auth.example.com/%0Aalert(1)",
        "https://auth.example.com/a b",
        "https://auth.example.com/\u{1b}]8;;",
        "https://auth.example.com/\n",
        "https:",
        "https://",
        "https:///path",
        "https://:443/path",
        "https://user@/path",
        "auth.example.com/authorize",
        "",
    ] {
        assert!(!is_allowed(HTTPS, url), "{url:?}");
    }
}

#[test]
fn an_http_server_takes_http_and_https_addresses() {
    assert!(is_allowed(HTTP, "http://127.0.0.1:8080/authorize"));
    assert!(is_allowed(HTTP, "https://auth.example.com/authorize"));
    assert!(!is_allowed(HTTP, "file:///etc/passwd"));
    assert!(!https_only(HTTP));
    assert!(https_only(HTTPS));
}

#[test]
fn a_refusal_names_the_role_and_escapes_the_address() {
    let failure = require(HTTPS, "token endpoint", "file:///\u{1b}[2J").unwrap_err();

    assert_eq!(failure.code, "mcp_oauth.endpoint_refused");
    assert_eq!(
        failure.what,
        r"the token endpoint `file:///\u{1b}[2J` is not an https address"
    );
}

/// Discovery past the 401 for `server`, over metadata naming `issuer` and the
/// three endpoints; also the URLs asked for.
fn discover(
    server: &str,
    challenge: &str,
    [issuer, authorization, token, registration]: [&str; 4],
) -> (Result<OAuthEndpoints, Failure>, Vec<String>) {
    let asked = RefCell::new(Vec::new());
    let outcome = endpoints_from_challenge(server, challenge, &|url| {
        asked.borrow_mut().push(url.to_owned());
        Ok(Some(
            serde_json::json!({
                "authorization_servers": [issuer],
                "authorization_endpoint": authorization,
                "token_endpoint": token,
                "registration_endpoint": registration,
            })
            .to_string(),
        ))
    });
    (outcome, asked.into_inner())
}

#[test]
fn each_address_the_server_publishes_is_checked() {
    let good = "https://auth.example.com";
    for (index, role) in [
        "issuer",
        "authorization endpoint",
        "token endpoint",
        "registration endpoint",
    ]
    .into_iter()
    .enumerate()
    {
        let mut addresses = [good; 4];
        if let Some(address) = addresses.get_mut(index) {
            *address = "http://auth.example.com/x";
        }
        let (outcome, asked) = discover(HTTPS, "", addresses);

        let failure = outcome.unwrap_err();
        assert_eq!(failure.code, "mcp_oauth.endpoint_refused");
        assert!(
            failure
                .what
                .starts_with(&format!("the {role} `http://auth.example.com/x`")),
            "{}",
            failure.what
        );
        // A refused issuer is never asked for its metadata.
        assert_eq!(asked.len(), if index == 0 { 1 } else { 2 }, "{asked:?}");
    }
}

#[test]
fn an_http_server_discovers_http_and_https_addresses() {
    let (outcome, _) = discover(
        HTTP,
        "",
        [
            "http://127.0.0.1:8080",
            "https://auth.example.com/authorize",
            "http://127.0.0.1:8080/token",
            "http://127.0.0.1:8080/register",
        ],
    );
    assert!(outcome.is_ok(), "{outcome:?}");
}

#[test]
fn a_challenge_pointing_at_a_refused_address_names_none() {
    let good = "https://auth.example.com";
    for url in ["http://mcp.example.com/meta", "file:///etc/passwd"] {
        let challenge = format!(r#"Bearer scope="read", resource_metadata="{url}""#);
        let (outcome, asked) = discover(HTTPS, &challenge, [good; 4]);

        assert_eq!(outcome.unwrap().challenge_scope.as_deref(), Some("read"));
        assert_eq!(
            asked.first().map(String::as_str),
            Some("https://mcp.example.com/.well-known/oauth-protected-resource/v1")
        );
    }
}
