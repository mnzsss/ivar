#![allow(clippy::unwrap_used, clippy::expect_used, clippy::type_complexity)]

use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::Duration;

use crate::action::mcp::auth::{
    Preregistration,
    flow::{self, FlowOps},
    preregister::Preregistered,
};
use crate::domain::mcp::{McpOauth, McpServerDef};
use crate::domain::provider::Provider;
use crate::error::Failure;
use crate::infra::http_callback::{AuthorizationCode, CallbackServer};
use crate::infra::mcp_oauth::{self, DiscoveryOutcome, OAuthEndpoints};
use crate::infra::oauth::{self, AuthMode, Tokens};
use crate::store::mcp_tokens::McpToken;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PipelineEvent {
    Preregister,
    Discover,
    Bind,
    OutputUrl,
    Wait,
    Exchange,
    Write,
    Verify,
}

struct MockOps {
    events: RefCell<Vec<PipelineEvent>>,
    fail_at: Option<PipelineEvent>,
    /// The server name and token step 8 stored.
    written: RefCell<Option<(String, McpToken)>>,
    /// What step 2 hands back. Defaults to a client already registered with a
    /// secret; the regression test below swaps in what Figma returns.
    prereg: Option<Preregistered>,
    /// When set, `discover` reports this token endpoint and `exchange` performs
    /// the real [`oauth::exchange_code`] against it instead of faking success.
    token_endpoint: Option<String>,
    /// `discover` asks the server at the URL, for a loopback one.
    real_discovery: bool,
    provider: Provider,
}

impl Default for MockOps {
    fn default() -> Self {
        Self {
            events: RefCell::new(Vec::new()),
            fail_at: None,
            written: RefCell::new(None),
            prereg: None,
            token_endpoint: None,
            real_discovery: false,
            provider: Provider::OpenCode,
        }
    }
}

impl FlowOps for MockOps {
    fn provider(&self) -> Provider {
        self.provider
    }
    fn preregister(
        &self,
        _: &McpServerDef,
        _: &str,
        _: &OAuthEndpoints,
    ) -> Result<Preregistered, flow::FlowFailure> {
        self.events.borrow_mut().push(PipelineEvent::Preregister);
        if self.fail_at == Some(PipelineEvent::Preregister) {
            return Err(flow::FlowFailure::refusal(Failure::failed("fail", "fail")));
        }
        Ok(match &self.prereg {
            Some(prereg) => Preregistered {
                report: prereg.report.clone(),
                client_id: prereg.client_id.clone(),
                secret: prereg.secret.clone(),
                auth_mode: prereg.auth_mode,
            },
            None => Preregistered {
                report: Preregistration::NotNeeded,
                client_id: Some("id".to_owned()),
                secret: Some(("VAR".to_owned(), "secret".to_owned())),
                auth_mode: AuthMode::ClientSecretPost,
            },
        })
    }
    fn discover(&self, url: &str) -> Result<DiscoveryOutcome, Failure> {
        self.events.borrow_mut().push(PipelineEvent::Discover);
        if self.real_discovery {
            return mcp_oauth::discover_oauth_endpoints(url);
        }
        if self.fail_at == Some(PipelineEvent::Discover) {
            return Err(Failure::failed("fail", "fail"));
        }
        Ok(DiscoveryOutcome::Endpoints(OAuthEndpoints {
            authorization_endpoint: "a".to_owned(),
            token_endpoint: self
                .token_endpoint
                .clone()
                .unwrap_or_else(|| "t".to_owned()),
            resource: None,
            scopes_supported: None,
            challenge_scope: None,
            resource_scopes: None,
            registration_endpoint: None,
            client_id_metadata_document_supported: false,
        }))
    }
    fn discover_unchallenged(&self, url: &str) -> Result<OAuthEndpoints, Failure> {
        mcp_oauth::discover_unchallenged_endpoints(url)
    }
    fn bind(&self, _: &str, _: &str, _: u16) -> Result<CallbackServer, Failure> {
        self.events.borrow_mut().push(PipelineEvent::Bind);
        if self.fail_at == Some(PipelineEvent::Bind) {
            return Err(Failure::failed("fail", "fail"));
        }
        CallbackServer::bind_on("state", Duration::from_secs(1))
    }
    fn output_url(&self, _: &str) {
        self.events.borrow_mut().push(PipelineEvent::OutputUrl);
    }
    fn wait_code(&self, _: CallbackServer) -> Result<AuthorizationCode, Failure> {
        self.events.borrow_mut().push(PipelineEvent::Wait);
        if self.fail_at == Some(PipelineEvent::Wait) {
            return Err(Failure::failed("fail", "fail"));
        }
        Ok(AuthorizationCode("code".to_owned()))
    }
    fn exchange(
        &self,
        endpoint: &str,
        code: &str,
        redirect_uri: &str,
        verifier: &str,
        id: &str,
        secret: Option<&str>,
        mode: AuthMode,
        resource: Option<&str>,
    ) -> Result<Tokens, Failure> {
        self.events.borrow_mut().push(PipelineEvent::Exchange);
        if self.fail_at == Some(PipelineEvent::Exchange) {
            return Err(Failure::failed("fail", "fail"));
        }
        if self.token_endpoint.is_some() {
            return oauth::exchange_code(
                endpoint,
                code,
                redirect_uri,
                &oauth::CodeVerifier(verifier.to_owned()),
                id,
                secret,
                mode,
                resource,
            );
        }
        Ok(Tokens {
            access_token: "at".to_owned(),
            refresh_token: None,
            expires_at: None,
            scope: None,
        })
    }
    fn write(&self, server: &str, token: &McpToken) -> Result<(), Failure> {
        self.events.borrow_mut().push(PipelineEvent::Write);
        *self.written.borrow_mut() = Some((server.to_owned(), token.clone()));
        if self.fail_at == Some(PipelineEvent::Write) {
            return Err(Failure::failed("fail", "fail"));
        }
        Ok(())
    }
    fn verify(&self, _: &str) -> Result<bool, Failure> {
        self.events.borrow_mut().push(PipelineEvent::Verify);
        if self.fail_at == Some(PipelineEvent::Verify) {
            return Err(Failure::failed("fail", "fail"));
        }
        Ok(true)
    }
}

#[test]
fn discovery_failure_does_not_write_credentials() {
    let ops = MockOps {
        fail_at: Some(PipelineEvent::Discover),
        ..Default::default()
    };
    let server = McpServerDef::new("figma", "http").url("https://mcp.figma.com/mcp");
    let _ = flow::run_internal_flow_pipeline(&ops, &server, "figma");
    assert!(ops.written.borrow().is_none());
}

#[test]
fn callback_failure_does_not_write_credentials() {
    let ops = MockOps {
        fail_at: Some(PipelineEvent::Wait),
        ..Default::default()
    };
    let server = McpServerDef::new("figma", "http").url("https://mcp.figma.com/mcp");
    let _ = flow::run_internal_flow_pipeline(&ops, &server, "figma");
    assert!(ops.written.borrow().is_none());
}

#[test]
fn exchange_failure_does_not_write_credentials() {
    let ops = MockOps {
        fail_at: Some(PipelineEvent::Exchange),
        ..Default::default()
    };
    let server = McpServerDef::new("figma", "http").url("https://mcp.figma.com/mcp");
    let _ = flow::run_internal_flow_pipeline(&ops, &server, "figma");
    assert!(ops.written.borrow().is_none());
}

#[test]
fn successful_flow_runs_in_contract_order() {
    let ops = MockOps::default();
    let server = McpServerDef::new("figma", "http").url("https://mcp.figma.com/mcp");
    let _ = flow::run_internal_flow_pipeline(&ops, &server, "figma");
    assert_eq!(
        *ops.events.borrow(),
        vec![
            PipelineEvent::Discover,
            PipelineEvent::Preregister,
            PipelineEvent::Bind,
            PipelineEvent::OutputUrl,
            PipelineEvent::Wait,
            PipelineEvent::Exchange,
            PipelineEvent::Write,
            PipelineEvent::Verify
        ]
    );
}

#[test]
fn internal_flow_threads_omp_provider_through_to_credential_installer() {
    let ops = MockOps {
        fail_at: None,
        provider: Provider::Omp,
        ..Default::default()
    };
    let server = McpServerDef::new("figma", "http").url("https://mcp.figma.com/mcp");
    let run = flow::run_internal_flow_pipeline(&ops, &server, "figma").unwrap();
    assert_eq!(run.provider, Provider::Omp);
    assert_eq!(ops.provider(), Provider::Omp);
    assert!(ops.written.borrow().is_some());
}

#[test]
fn successful_flow_builds_the_hall_token_under_the_manifest_name() {
    let ops = MockOps::default();
    let server = McpServerDef::new("figma", "http").url("https://mcp.figma.com/mcp");
    let _ = flow::run_internal_flow_pipeline(&ops, &server, "acme-figma");
    let (name, token) = ops.written.borrow().clone().unwrap();
    assert_eq!(name, "figma");
    assert_eq!(
        token,
        McpToken {
            server_url: "https://mcp.figma.com/mcp".to_owned(),
            token_endpoint: "t".to_owned(),
            resource: None,
            client_id: "id".to_owned(),
            client_secret: Some("secret".to_owned()),
            auth_mode: AuthMode::ClientSecretPost,
            access_token: "at".to_owned(),
            refresh_token: None,
            expires_at: None,
        }
    );
}

// -- fresh-registration regression --------------------------------------

/// What Figma's registration endpoint returns (measured 2026-08-26):
/// a `client_secret` alongside `token_endpoint_auth_method: "none"`.
const FIGMA_REGISTRATION_RESPONSE: &str = r#"{
    "client_id": "VGup4YT70EEtoQUwR0OEwB",
    "client_secret": "the-secret",
    "token_endpoint_auth_method": "none"
}"#;

/// A one-shot stand-in for Figma's token endpoint: 400 `Client secret is
/// required` unless the form body carries a `client_secret`, matching the
/// real endpoint. Returns its URL.
fn figma_like_token_endpoint() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());

        let mut content_length = 0usize;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" {
                break;
            }
            if line.to_ascii_lowercase().starts_with("content-length:") {
                content_length = line.split(':').nth(1).unwrap().trim().parse().unwrap();
            }
        }
        let mut body = vec![0u8; content_length];
        reader.read_exact(&mut body).unwrap();
        let body = String::from_utf8(body).unwrap();

        let response = if body.contains("client_secret=") {
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"access_token\":\"at\"}"
        } else {
            "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\n\r\n\
             {\"error\":\"Client secret is required\"}"
        };
        stream.write_all(response.as_bytes()).unwrap();
        stream.shutdown(std::net::Shutdown::Both).unwrap();
    });

    format!("http://127.0.0.1:{port}")
}

#[test]
fn fresh_figma_registration_sends_the_client_secret_to_the_token_endpoint() {
    let info: mcp_oauth::ClientInfo = serde_json::from_str(FIGMA_REGISTRATION_RESPONSE).unwrap();
    let ops = MockOps {
        prereg: Some(Preregistered {
            report: Preregistration::Registered {
                client_id: info.client_id.clone(),
            },
            client_id: Some(info.client_id.clone()),
            secret: info
                .client_secret
                .clone()
                .map(|s| ("IVAR_MCP_FIGMA_SECRET".to_owned(), s)),
            auth_mode: info.auth_mode(),
        }),
        token_endpoint: Some(figma_like_token_endpoint()),
        ..Default::default()
    };

    let server = McpServerDef::new("figma", "http").url("https://mcp.figma.com/mcp");
    let result = flow::run_internal_flow_pipeline(&ops, &server, "figma");

    assert!(
        result.is_ok(),
        "token exchange rejected: {:?}",
        result.err().map(|f| f.failure.what)
    );
}

#[test]
fn a_server_with_no_client_identification_says_how_to_declare_one() {
    let ops = MockOps {
        prereg: Some(Preregistered {
            report: Preregistration::NotNeeded,
            client_id: None,
            secret: None,
            auth_mode: AuthMode::None,
        }),
        provider: Provider::Omp,
        ..Default::default()
    };
    let server = McpServerDef::new("prisda", "http").url("https://mcp.prisda.test/mcp");

    let refused = flow::run_internal_flow_pipeline(&ops, &server, "prisda")
        .expect_err("no client_id means no authorize URL");
    assert!(refused.falls_back);
    let failure = refused.failure;

    assert_eq!(failure.code, "flow.no_client_id");
    assert!(failure.what.contains("prisda"), "{}", failure.what);
    assert!(
        failure.what.contains("oauth.client_id"),
        "the fix names the manifest field: {}",
        failure.what
    );
    assert_eq!(
        failure.actual.as_deref(),
        Some("no client_id metadata document support and no registration_endpoint")
    );
}

#[test]
fn only_what_the_server_refuses_falls_back() {
    let server = McpServerDef::new("figma", "http").url("https://mcp.figma.com/mcp");
    for (fail_at, falls_back) in [
        (PipelineEvent::Discover, true),
        (PipelineEvent::Preregister, true),
        (PipelineEvent::Bind, false),
        (PipelineEvent::Wait, false),
        (PipelineEvent::Exchange, false),
        (PipelineEvent::Write, false),
        (PipelineEvent::Verify, false),
    ] {
        let ops = MockOps {
            fail_at: Some(fail_at),
            ..Default::default()
        };
        let failed = flow::run_internal_flow_pipeline(&ops, &server, "figma").unwrap_err();
        assert_eq!(failed.falls_back, falls_back, "{:?}", ops.fail_at);
    }
}

// -- a proxied server that asks for no login ----------------------------

/// A loopback MCP server that serves `initialize` with no challenge. With
/// `metadata`, its well-known locations say where to log in all the same.
fn open_server(metadata: bool) -> String {
    open_server_publishing(metadata, metadata)
}

/// [`open_server`], with the resource's and the issuer's metadata apart.
fn open_server_publishing(resource: bool, issuer: bool) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let origin = base.clone();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut reader = BufReader::new(stream.unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut length = 0;
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 2 {
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
                line.clear();
            }
            reader.read_exact(&mut vec![0; length]).unwrap();
            let (status, body) = if request_line.starts_with("POST ") {
                ("200 OK", "{}".to_owned())
            } else if resource && request_line.contains("oauth-protected-resource") {
                (
                    "200 OK",
                    format!(r#"{{"authorization_servers":["{origin}"]}}"#),
                )
            } else if issuer && request_line.contains("oauth-authorization-server") {
                (
                    "200 OK",
                    format!(
                        r#"{{"authorization_endpoint":"{origin}/authorize","token_endpoint":"{origin}/token"}}"#
                    ),
                )
            } else {
                ("404 Not Found", String::new())
            };
            write!(
                reader.get_mut(),
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    format!("{base}/mcp")
}

fn proxied(url: &str) -> McpServerDef {
    McpServerDef::new("linear", "http")
        .url(url)
        .oauth(McpOauth {
            client_id: "id".to_owned(),
            client_secret_env: None,
            resource: None,
            token_url: None,
        })
}

fn asking_the_server() -> MockOps {
    MockOps {
        real_discovery: true,
        ..Default::default()
    }
}

#[test]
fn a_proxied_server_that_asks_for_no_login_is_logged_in_from_its_metadata() {
    let url = open_server(true);
    let ops = asking_the_server();

    flow::run_internal_flow_pipeline(&ops, &proxied(&url), "acme-linear").unwrap();

    let (_, token) = ops.written.borrow().clone().expect("no token was stored");
    assert!(
        token.token_endpoint.ends_with("/token"),
        "{}",
        token.token_endpoint
    );
    assert_eq!(token.server_url, url);
}

#[test]
fn a_proxied_server_with_no_login_to_find_is_a_failure_not_a_success() {
    let url = open_server(false);
    let ops = asking_the_server();

    let failed = flow::run_internal_flow_pipeline(&ops, &proxied(&url), "acme-linear")
        .expect_err("nothing was stored, so the login did not work");

    assert!(!failed.falls_back);
    assert_eq!(failed.failure.code, "flow.no_login_challenge");
    for part in ["`linear`", "no login", "`oauth` block"] {
        assert!(
            failed.failure.what.contains(part),
            "{}",
            failed.failure.what
        );
    }
    assert!(ops.written.borrow().is_none());
}

#[test]
fn a_server_with_no_oauth_block_that_publishes_metadata_is_logged_in() {
    let url = open_server(true);
    let ops = asking_the_server();
    let server = McpServerDef::new("docs", "http").url(&url);

    flow::run_internal_flow_pipeline(&ops, &server, "acme-docs").unwrap();

    let (name, token) = ops.written.borrow().clone().expect("no token was stored");
    assert_eq!(name, "docs");
    assert_eq!(token.server_url, url);
}

#[test]
fn a_server_with_no_oauth_block_and_no_metadata_needs_no_login() {
    let url = open_server(false);
    let ops = asking_the_server();
    let server = McpServerDef::new("docs", "http").url(&url);

    let run = flow::run_internal_flow_pipeline(&ops, &server, "acme-docs").unwrap();

    assert!(matches!(
        run.preregistration,
        Preregistration::NoAuthRequired
    ));
    assert!(ops.written.borrow().is_none());
}

#[test]
fn a_server_with_no_oauth_block_and_an_unreadable_issuer_falls_back() {
    let url = open_server_publishing(true, false);
    let ops = asking_the_server();
    let server = McpServerDef::new("docs", "http").url(&url);

    let failed = flow::run_internal_flow_pipeline(&ops, &server, "acme-docs").unwrap_err();

    assert!(failed.falls_back);
    assert_eq!(failed.failure.code, "mcp_oauth.discover_auth_metadata");
    assert!(ops.written.borrow().is_none());
}

#[path = "pipeline/metadata.rs"]
mod metadata;
