#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread;

use super::*;
use crate::infra::oauth::AuthMode;

fn deadline() -> Deadline {
    Deadline::after(DISCOVERY_BUDGET)
}

#[test]
fn discovery_failures_are_coded_to_the_generic_module_not_the_vendor() {
    let malformed = "{not json";
    let failure =
        parse_authorization_metadata(malformed).expect_err("malformed metadata must fail");
    assert_eq!(failure.code, "mcp_oauth.auth_metadata_parse");
    assert!(
        !failure.code.starts_with("figma."),
        "a generic discovery failure must not be reported as a Figma failure"
    );
}

#[test]
fn resource_metadata_without_an_authorization_server_is_coded_generically() {
    let empty = r#"{"authorization_servers": []}"#;
    let failure =
        parse_resource_metadata(empty).expect_err("an empty authorization_servers array must fail");
    assert_eq!(
        failure.code,
        "mcp_oauth.resource_metadata_no_authorization_server"
    );
}

// -- discovery correctness (offline) ---------------------------------------

#[test]
fn parse_www_authenticate_resource_metadata_in_various_orders() {
    let header1 = r#"Bearer realm="Figma", resource_metadata="https://mcp.figma.com/.well-known/oauth-protected-resource""#;
    let header2 = r#"Bearer resource_metadata="https://mcp.figma.com/.well-known/oauth-protected-resource", realm="Figma""#;
    let expected = Some("https://mcp.figma.com/.well-known/oauth-protected-resource".to_owned());
    assert_eq!(parse_www_authenticate_resource_metadata(header1), expected);
    assert_eq!(parse_www_authenticate_resource_metadata(header2), expected);
}

#[test]
fn parse_www_authenticate_missing_or_malformed() {
    assert_eq!(
        parse_www_authenticate_resource_metadata("Bearer realm=Figma"),
        None
    );
    assert_eq!(
        parse_www_authenticate_resource_metadata("Bearer resource_metadata="),
        Some("".to_owned())
    );
}

#[test]
fn parse_resource_metadata_errors() {
    // No authorization_servers
    let malformed = r#"{"resource":"https://api.figma.com"}"#;
    assert!(parse_resource_metadata(malformed).is_err());
}

#[test]
fn parse_authorization_metadata_errors() {
    // Missing token_endpoint
    let malformed = r#"{"authorization_endpoint":"https://auth.example.com/authorize"}"#;
    assert!(parse_authorization_metadata(malformed).is_err());
}

// -- reproduction of 405 error ---------------------------------------------
#[test]
fn discover_oauth_endpoints_repro_405() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let metadata_url = format!("{url}/metadata");

    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();

            let response = if request_line.starts_with("GET /metadata ") {
                let body = r#"{"authorization_servers": []}"#;
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
            } else if request_line.starts_with("GET") {
                "HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\n\r\n".to_owned()
            } else {
                format!(
                    "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Bearer resource_metadata=\"{metadata_url}\"\r\nContent-Length: 0\r\n\r\n"
                )
            };
            stream.write_all(response.as_bytes()).unwrap();
        }
    });

    let failure = discover_oauth_endpoints(&url, &deadline())
        .expect_err("an empty authorization_servers array must stop discovery at step 2");
    assert_eq!(
        failure.code, "mcp_oauth.resource_metadata_no_authorization_server",
        "discovery must pass the 401 challenge and parse the resource metadata: {failure:?}"
    );
}

#[test]
fn a_secret_with_auth_method_none_still_means_client_secret_post() {
    // Figma echoes back the `"none"` it was sent while issuing a secret its
    // token endpoint then demands.
    let info: ClientInfo = serde_json::from_str(
        r#"{"client_id":"id","client_secret":"s","token_endpoint_auth_method":"none"}"#,
    )
    .unwrap();
    assert_eq!(info.auth_mode(), AuthMode::ClientSecretPost);
}

#[test]
fn no_secret_with_auth_method_none_stays_a_public_client() {
    let info: ClientInfo =
        serde_json::from_str(r#"{"client_id":"id","token_endpoint_auth_method":"none"}"#).unwrap();
    assert_eq!(info.auth_mode(), AuthMode::None);
}

#[test]
fn authorization_metadata_carries_the_registration_endpoint() {
    let json = r#"{
        "issuer": "https://mcp.linear.app",
        "authorization_endpoint": "https://mcp.linear.app/authorize",
        "token_endpoint": "https://mcp.linear.app/token",
        "registration_endpoint": "https://mcp.linear.app/register",
        "scopes_supported": ["read", "write"]
    }"#;
    let endpoints = parse_authorization_metadata(json).expect("valid RFC 8414 metadata");
    assert_eq!(
        endpoints.registration_endpoint.as_deref(),
        Some("https://mcp.linear.app/register")
    );
}

#[test]
fn authorization_metadata_without_a_registration_endpoint_is_still_valid() {
    let json = r#"{
        "issuer": "https://mcp.figma.com",
        "authorization_endpoint": "https://mcp.figma.com/authorize",
        "token_endpoint": "https://mcp.figma.com/token"
    }"#;
    let endpoints = parse_authorization_metadata(json).expect("registration_endpoint is optional");
    assert_eq!(endpoints.registration_endpoint, None);
}

#[test]
fn a_registration_without_a_secret_is_a_public_client() {
    let body = r#"{
        "client_id": "Uk1eiX5O6ndVHwo_",
        "redirect_uris": ["http://127.0.0.1:19876/callback"],
        "token_endpoint_auth_method": "none",
        "client_id_issued_at": 1788544707
    }"#;
    let info = parse_registration_response(body).expect("a valid RFC 7591 response");
    assert_eq!(info.client_id, "Uk1eiX5O6ndVHwo_");
    assert_eq!(info.client_secret, None);
    assert_eq!(info.auth_mode(), crate::infra::oauth::AuthMode::None);
}

#[test]
fn a_registration_carrying_a_secret_is_confidential_even_when_it_says_none() {
    let body = r#"{
        "client_id": "abc",
        "client_secret": "shh",
        "token_endpoint_auth_method": "none"
    }"#;
    let info = parse_registration_response(body).expect("a valid RFC 7591 response");
    assert_eq!(
        info.auth_mode(),
        crate::infra::oauth::AuthMode::ClientSecretPost,
        "a response carrying a secret is confidential regardless of what it claims"
    );
}

#[test]
fn a_registration_response_that_is_not_json_names_the_generic_module() {
    let failure = parse_registration_response("<html>502</html>")
        .expect_err("HTML is not a registration response");
    assert_eq!(failure.code, "mcp_oauth.register_client_parse");
}

#[test]
fn a_server_that_answers_200_needs_no_auth() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            let _ = reader.read_line(&mut request_line);
            // drain headers
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                    break;
                }
            }
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
            );
        }
    });

    let url = format!("http://127.0.0.1:{port}/mcp");
    let outcome = discover_oauth_endpoints(&url, &deadline()).expect("200 is not an error");
    assert!(
        matches!(outcome, DiscoveryOutcome::NoAuthRequired),
        "a server that serves initialize without a challenge requires no auth"
    );
}

#[test]
fn an_unexpected_status_is_still_a_failure() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            let _ = reader.read_line(&mut request_line);
            // drain headers
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                    break;
                }
            }
            let _ = stream
                .write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    });

    let url = format!("http://127.0.0.1:{port}/mcp");
    let failure =
        discover_oauth_endpoints(&url, &deadline()).expect_err("500 is not a clean outcome");
    assert_eq!(failure.code, "mcp_oauth.discover_unexpected_status");
}

/// MCP's Streamable HTTP transport requires the client to accept both
/// `application/json` and `text/event-stream`; a server is entitled to answer
/// `406 Not Acceptable` when it does not. Cloudflare's servers do exactly
/// that, so omitting the header turned a server needing no auth into a
/// reported failure — the false failure `R-NO-AUTH-SERVER` exists to remove.
#[test]
fn discovery_accepts_both_streamable_http_content_types() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let recorder = std::sync::Arc::clone(&seen);

    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            let _ = reader.read_line(&mut request_line);
            let mut headers = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                    break;
                }
                headers.push_str(&line);
            }
            *recorder.lock().unwrap() = headers;
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
            );
        }
    });

    let url = format!("http://127.0.0.1:{port}/mcp");
    let _ = discover_oauth_endpoints(&url, &deadline());

    let headers = seen.lock().unwrap().to_lowercase();
    let accept = headers
        .lines()
        .find(|l| l.starts_with("accept:"))
        .expect("discovery must send an Accept header");
    assert!(
        accept.contains("application/json") && accept.contains("text/event-stream"),
        "MCP Streamable HTTP requires both content types; got `{accept}`"
    );
}

#[test]
fn authorization_metadata_carries_client_id_metadata_document_support() {
    let json = r#"{
        "issuer": "https://mcp.prisda.test/api/auth",
        "authorization_endpoint": "https://mcp.prisda.test/api/auth/oauth2/authorize",
        "token_endpoint": "https://mcp.prisda.test/api/auth/oauth2/token",
        "client_id_metadata_document_supported": true
    }"#;
    let endpoints = parse_authorization_metadata(json).expect("valid RFC 8414 metadata");
    assert!(endpoints.client_id_metadata_document_supported);
    assert_eq!(endpoints.registration_endpoint, None);
}

#[test]
fn authorization_metadata_without_the_flag_does_not_support_metadata_documents() {
    let json = r#"{
        "issuer": "https://mcp.figma.com",
        "authorization_endpoint": "https://mcp.figma.com/authorize",
        "token_endpoint": "https://mcp.figma.com/token"
    }"#;
    let endpoints = parse_authorization_metadata(json).expect("the flag is optional");
    assert!(!endpoints.client_id_metadata_document_supported);
}

// -- discovery locations and scopes (offline) --------------------------------

#[test]
fn an_issuer_with_a_path_is_looked_up_in_three_places_in_order() {
    assert_eq!(
        authorization_metadata_urls("https://auth.example.com/issuer/v1/"),
        [
            "https://auth.example.com/.well-known/oauth-authorization-server/issuer/v1",
            "https://auth.example.com/issuer/v1/.well-known/openid-configuration",
            "https://auth.example.com/issuer/v1/.well-known/oauth-authorization-server",
        ]
    );
}

#[test]
fn an_issuer_without_a_path_lists_no_location_twice() {
    assert_eq!(
        authorization_metadata_urls("https://auth.example.com"),
        [
            "https://auth.example.com/.well-known/oauth-authorization-server",
            "https://auth.example.com/.well-known/openid-configuration",
        ]
    );
}

const ISSUER_METADATA: &str = r#"{
    "authorization_endpoint": "https://auth.example.com/authorize",
    "token_endpoint": "https://auth.example.com/token",
    "scopes_supported": ["offline_access"]
}"#;

/// Runs discovery past the 401 over `pages` (URL, body of a 200); any other
/// URL answers non-200. Also returns the URLs asked for, in order.
fn discover_over(
    challenge: &str,
    pages: &[(&str, &str)],
) -> (Result<OAuthEndpoints, Failure>, Vec<String>) {
    let asked = std::cell::RefCell::new(Vec::new());
    let outcome = endpoints_from_challenge("https://mcp.example.com/v1?tab=1", challenge, &|url| {
        asked.borrow_mut().push(url.to_owned());
        Ok(pages
            .iter()
            .find(|(page, _)| *page == url)
            .map(|(_, body)| (*body).to_owned()))
    });
    (outcome, asked.into_inner())
}

#[test]
fn discovery_keeps_the_scopes_of_the_challenge_and_of_the_resource() {
    let (outcome, asked) = discover_over(
        r#"Bearer error="invalid_token", error_description="expired, log in", scope="read,all write", resource_metadata="https://mcp.example.com/meta""#,
        &[
            (
                "https://mcp.example.com/meta",
                r#"{"authorization_servers":["https://auth.example.com/tenant"],"resource":"https://mcp.example.com/v1","scopes_supported":["read:board"]}"#,
            ),
            (
                "https://auth.example.com/tenant/.well-known/openid-configuration",
                ISSUER_METADATA,
            ),
        ],
    );
    let endpoints = outcome.expect("discovery over fixtures");

    assert_eq!(endpoints.challenge_scope.as_deref(), Some("read,all write"));
    assert_eq!(
        endpoints.resource_scopes,
        Some(vec!["read:board".to_owned()])
    );
    assert_eq!(
        endpoints.scopes_supported,
        Some(vec!["offline_access".to_owned()])
    );
    assert_eq!(
        endpoints.resource.as_deref(),
        Some("https://mcp.example.com/v1")
    );
    assert_eq!(
        asked,
        [
            "https://mcp.example.com/meta",
            "https://auth.example.com/.well-known/oauth-authorization-server/tenant",
            "https://auth.example.com/tenant/.well-known/openid-configuration",
        ]
    );
}

#[test]
fn a_challenge_without_resource_metadata_falls_back_to_the_well_known_locations() {
    let (outcome, asked) = discover_over(
        "Bearer",
        &[
            // A 200 that is not metadata is skipped, not taken.
            (
                "https://mcp.example.com/.well-known/oauth-protected-resource/v1",
                "<html></html>",
            ),
            (
                "https://mcp.example.com/.well-known/oauth-protected-resource",
                r#"{"authorization_servers":["https://auth.example.com"]}"#,
            ),
            (
                "https://auth.example.com/.well-known/oauth-authorization-server",
                ISSUER_METADATA,
            ),
        ],
    );
    let endpoints = outcome.expect("discovery over fixtures");

    assert_eq!(endpoints.challenge_scope, None);
    assert_eq!(endpoints.resource_scopes, None);
    assert_eq!(
        asked,
        [
            "https://mcp.example.com/.well-known/oauth-protected-resource/v1",
            "https://mcp.example.com/.well-known/oauth-protected-resource",
            "https://auth.example.com/.well-known/oauth-authorization-server",
        ]
    );
}

#[test]
fn a_server_publishing_no_metadata_anywhere_fails_and_names_the_step() {
    let (outcome, asked) = discover_over("", &[]);
    let failure = outcome.expect_err("no resource metadata anywhere");
    assert_eq!(failure.code, "mcp_oauth.discover_resource_metadata");
    assert_eq!(asked.len(), 2, "both well-known locations: {asked:?}");

    let (outcome, asked) = discover_over(
        r#"Bearer resource_metadata="https://mcp.example.com/meta""#,
        &[(
            "https://mcp.example.com/meta",
            r#"{"authorization_servers":["https://auth.example.com/tenant"]}"#,
        )],
    );
    let failure = outcome.expect_err("no issuer metadata anywhere");
    assert_eq!(failure.code, "mcp_oauth.discover_auth_metadata");
    assert_eq!(
        asked.len(),
        4,
        "the header's URL, then all three: {asked:?}"
    );
}

#[test]
fn a_malformed_registration_response_quotes_no_value() {
    let failure =
        parse_registration_response(r#"{"client_secret":"sk-secret-value"}"#).unwrap_err();

    let rendered = format!("{failure:?}");
    assert!(!rendered.contains("sk-secret-value"), "{rendered}");
}

#[path = "mcp_oauth/failures.rs"]
mod failures;
