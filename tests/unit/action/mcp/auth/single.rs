#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::cell::{Cell, RefCell};
use std::io::Write;
use std::net::{Ipv6Addr, TcpListener, TcpStream};
use std::time::Duration;

use camino::Utf8PathBuf;
use tempfile::TempDir;

use super::super::flow::{self, FlowOps};
use super::super::preregister::{Preregistered, preregister_if_needed};
use super::super::{AuthMethod, auth_with, prior_states};
use super::*;
use crate::action::Ctx;
use crate::domain::mcp::McpOauth;
use crate::error::Outcome;
use crate::infra::http_callback::{AuthorizationCode, CIMD_CLIENT_ID, CallbackServer};
use crate::infra::mcp_oauth::{DiscoveryOutcome, OAuthEndpoints};
use crate::infra::oauth::{AuthMode, Tokens};
use crate::infra::slack;
use crate::store::mcp_secrets::McpSecrets;
use crate::test_support::{hall_root, utf8_temp_dir};

#[path = "single/failures.rs"]
mod failures;

const THREE: [&str; 3] = ["claude-code", "opencode", "omp"];

/// What the fake authorization server offers, and what was asked of it.
struct Fake {
    cimd: bool,
    refresh_token: Option<&'static str>,
    discovery_fails: bool,
    callback_fails: bool,
    discoveries: Cell<usize>,
    browsers: Cell<usize>,
    auth_url: RefCell<String>,
    redirect_uri: RefCell<String>,
    callback_port: Cell<u16>,
}

fn fake(cimd: bool, refresh_token: Option<&'static str>) -> Fake {
    Fake {
        cimd,
        refresh_token,
        discovery_fails: false,
        callback_fails: false,
        discoveries: Cell::new(0),
        browsers: Cell::new(0),
        auth_url: RefCell::new(String::new()),
        redirect_uri: RefCell::new(String::new()),
        callback_port: Cell::new(0),
    }
}

/// The real pre-registration and the real hall store; only the network and the
/// browser are faked.
struct HallOps<'a> {
    layout: &'a Layout,
    manifest: &'a Manifest,
    provider: Provider,
    fake: &'a Fake,
}

impl FlowOps for HallOps<'_> {
    fn provider(&self) -> Provider {
        self.provider
    }
    fn preregister(
        &self,
        server: &McpServerDef,
        name: &str,
        endpoints: &OAuthEndpoints,
    ) -> Result<Preregistered, FlowFailure> {
        preregister_if_needed(
            self.layout,
            self.manifest,
            self.provider,
            server,
            name,
            Some(endpoints),
        )
    }
    fn discover(&self, url: &str) -> Result<DiscoveryOutcome, Failure> {
        self.fake.discoveries.set(self.fake.discoveries.get() + 1);
        if self.fake.discovery_fails {
            return Err(Failure::failed(
                "mcp_oauth.discover_unexpected_status",
                "MCP server returned 503 instead of 401",
            ));
        }
        Ok(DiscoveryOutcome::Endpoints(OAuthEndpoints {
            authorization_endpoint: format!("{url}/authorize"),
            token_endpoint: format!("{url}/token"),
            resource: Some(url.to_owned()),
            scopes_supported: None,
            challenge_scope: None,
            resource_scopes: None,
            registration_endpoint: None,
            client_id_metadata_document_supported: self.fake.cimd,
        }))
    }
    fn discover_unchallenged(&self, _: &str) -> Result<OAuthEndpoints, Failure> {
        unreachable!("the fake always challenges")
    }
    fn bind(&self, state: &str, redirect_uri: &str, port: u16) -> Result<CallbackServer, Failure> {
        self.fake.callback_port.set(port);
        flow::bind_callback(state, redirect_uri, 0, Duration::from_secs(2))
    }
    fn output_url(&self, url: &str) {
        self.fake.browsers.set(self.fake.browsers.get() + 1);
        url.clone_into(&mut self.fake.auth_url.borrow_mut());
    }
    fn wait_code(&self, listener: CallbackServer) -> Result<AuthorizationCode, Failure> {
        if self.fake.callback_fails {
            return Err(Failure::failed("callback.timeout", "no callback arrived"));
        }
        let url = self.fake.auth_url.borrow();
        let state = url
            .split('&')
            .find_map(|param| param.strip_prefix("state="))
            .unwrap();
        let mut addr = listener.addr();
        if url.contains("redirect_uri=http%3A%2F%2Flocalhost%3A")
            && TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).is_ok()
        {
            addr.set_ip(Ipv6Addr::LOCALHOST.into());
        }
        let mut browser = TcpStream::connect(addr).unwrap();
        write!(
            browser,
            "GET /callback?code=code&state={state} HTTP/1.1\r\nHost: {}\r\n\r\n",
            addr
        )
        .unwrap();
        listener.wait()
    }
    fn exchange(
        &self,
        _: &str,
        _: &str,
        redirect_uri: &str,
        _: &str,
        _: &str,
        _: Option<&str>,
        _: AuthMode,
        _: Option<&str>,
    ) -> Result<Tokens, Failure> {
        redirect_uri.clone_into(&mut self.fake.redirect_uri.borrow_mut());
        Ok(Tokens {
            access_token: "at".to_owned(),
            refresh_token: self.fake.refresh_token.map(str::to_owned),
            expires_at: None,
            scope: None,
        })
    }
    fn write(&self, server: &str, token: &mcp_tokens::McpToken) -> Result<(), Failure> {
        mcp_tokens::write(self.layout, server, token)
    }
    fn verify(&self, server: &str) -> Result<bool, Failure> {
        Ok(mcp_tokens::read(self.layout, server)?.is_some())
    }
}

fn linear() -> McpServerDef {
    McpServerDef::new("linear", "http").url("https://mcp.linear.app/mcp")
}

fn slack() -> McpServerDef {
    McpServerDef::new("slack", "http").url("https://mcp.slack.com/mcp")
}

/// A server that offers neither a client metadata document nor a
/// registration endpoint, and that ivar holds no client for.
fn clientless() -> McpServerDef {
    McpServerDef::new("chat", "http").url("https://mcp.chat.example/mcp")
}

fn hall(providers: &[&str], server: &McpServerDef) -> (TempDir, Utf8PathBuf) {
    let (guard, root) = hall_root();
    let manifest = serde_json::json!({
        "version": crate::store::manifest::CURRENT_VERSION,
        "name": "acme",
        "integration": { "via": "local", "strategy": "squash" },
        "providers": { "available": providers, "default": providers[0] },
        "repos": [],
        "mcp": [serde_json::to_value(server).unwrap()],
    });
    crate::infra::fs::write_text(&Layout::at(root.clone()).manifest(), &manifest.to_string())
        .unwrap();
    (guard, root)
}

fn input(server: &str, provider: Option<&str>, all_providers: bool, force: bool) -> AuthInput {
    AuthInput {
        server: server.to_owned(),
        provider: provider.map(str::to_owned),
        all_providers,
        force,
    }
}

fn auth_in(
    root: &Utf8PathBuf,
    input: &AuthInput,
    fake: &Fake,
    probe: impl Fn(&Layout, &[Provider], &str, &McpServerDef) -> BTreeMap<Provider, CredentialState>,
) -> Outcome<AuthOutcome> {
    auth_with(
        &Ctx::new(root.clone()),
        input,
        probe,
        |layout, manifest, server, name, provider| {
            let ops = HallOps {
                layout,
                manifest,
                provider,
                fake,
            };
            flow::run_internal_flow_pipeline(&ops, server, name)
        },
    )
}

fn all_authenticated(
    _: &Layout,
    providers: &[Provider],
    _: &str,
    _: &McpServerDef,
) -> BTreeMap<Provider, CredentialState> {
    providers
        .iter()
        .map(|&p| (p, CredentialState::Authenticated))
        .collect()
}

fn none_probed(
    _: &Layout,
    _: &[Provider],
    _: &str,
    _: &McpServerDef,
) -> BTreeMap<Provider, CredentialState> {
    BTreeMap::new()
}

fn codes(report: &Report<AuthOutcome>) -> Vec<&'static str> {
    report.warnings.iter().map(|w| w.code).collect()
}

fn providers_of(report: &Report<AuthOutcome>) -> Vec<Provider> {
    report.value.runs.iter().map(|r| r.provider).collect()
}

fn oauth_client(root: &Utf8PathBuf) -> Option<String> {
    let manifest = Manifest::read(&Layout::at(root.clone())).unwrap().unwrap();
    manifest.mcp_servers()[0]
        .oauth
        .as_ref()
        .map(|oauth| oauth.client_id.clone())
}

// -- the single login ------------------------------------------------------

#[test]
fn one_login_stores_the_token_and_authenticates_every_listed_provider() {
    let (_guard, root) = hall(&THREE, &linear());
    let layout = Layout::at(root.clone());
    let server = fake(true, Some("rt"));

    let report = auth_in(
        &root,
        &input("linear", None, false, false),
        &server,
        prior_states,
    )
    .unwrap();

    assert_eq!(server.browsers.get(), 1);
    let runs = THREE.map(|provider| {
        serde_json::json!({
            "provider": provider,
            "preregistration": { "metadata_document": { "client_id": CIMD_CLIENT_ID } },
            "auth_method": "internal_o_auth_flow",
            "command": "ivar oauth",
            "authenticated": true,
        })
    });
    assert_eq!(
        serde_json::to_value(&report).unwrap(),
        serde_json::json!({ "ok": true, "server": "linear", "runs": runs })
    );

    let token = mcp_tokens::read(&layout, "linear").unwrap().unwrap();
    assert_eq!(token.server_url, "https://mcp.linear.app/mcp");
    assert_eq!(token.token_endpoint, "https://mcp.linear.app/mcp/token");
    assert_eq!(token.client_id, CIMD_CLIENT_ID);
    assert_eq!(token.access_token, "at");
    assert_eq!(token.refresh_token.as_deref(), Some("rt"));
    assert_eq!(oauth_client(&root).as_deref(), Some(CIMD_CLIENT_ID));
    for provider in [Provider::ClaudeCode, Provider::OpenCode, Provider::Omp] {
        let config = crate::infra::fs::read_text(&layout.mcp_config(&provider))
            .unwrap()
            .unwrap();
        assert!(config.contains("acme-linear"), "{provider}: {config}");
    }
}

#[test]
fn a_client_secret_is_stored_with_the_token() {
    const VAR: &str = "IVAR_TEST_SINGLE_LOGIN_SECRET";
    let registered = linear().oauth(McpOauth::new("registered", VAR));
    let (_guard, root) = hall(&["claude-code"], &registered);
    let layout = Layout::at(root.clone());
    McpSecrets::set_and_write(&layout, VAR, "s3cret").unwrap();
    let server = fake(false, Some("rt"));

    auth_in(
        &root,
        &input("linear", None, false, false),
        &server,
        prior_states,
    )
    .unwrap();

    let token = mcp_tokens::read(&layout, "linear").unwrap().unwrap();
    assert_eq!(token.client_id, "registered");
    assert_eq!(token.client_secret.as_deref(), Some("s3cret"));
    assert_eq!(token.auth_mode, AuthMode::ClientSecretPost);
}

#[test]
fn a_stored_token_opens_no_browser_for_any_provider() {
    let (_guard, root) = hall(&THREE, &linear());
    let server = fake(true, Some("rt"));
    let again = input("linear", None, false, false);
    auth_in(&root, &again, &server, prior_states).unwrap();

    let report = auth_in(&root, &again, &server, prior_states).unwrap();

    assert_eq!((server.discoveries.get(), server.browsers.get()), (1, 1));
    assert_eq!(report.value.runs.len(), 3);
    for run in &report.value.runs {
        assert!(run.authenticated);
        assert_eq!(run.auth_method, AuthMethod::AlreadyAuthenticated);
        assert!(run.command.is_empty());
    }
    assert!(report.warnings.is_empty());
}

#[test]
fn force_logs_in_again_over_a_valid_token() {
    let (_guard, root) = hall(&["claude-code"], &linear());
    let server = fake(true, Some("rt"));
    auth_in(
        &root,
        &input("linear", None, false, false),
        &server,
        prior_states,
    )
    .unwrap();

    let report = auth_in(
        &root,
        &input("linear", None, false, true),
        &server,
        prior_states,
    )
    .unwrap();

    assert_eq!(server.browsers.get(), 2);
    assert_eq!(
        report.value.runs[0].auth_method,
        AuthMethod::InternalOAuthFlow
    );
}

#[test]
fn the_provider_flags_change_nothing_and_say_so() {
    let (_guard, root) = hall(&THREE, &linear());
    let server = fake(true, Some("rt"));

    for flags in [
        input("linear", Some("opencode"), false, false),
        input("linear", None, true, false),
    ] {
        let report = auth_in(&root, &flags, &server, prior_states).unwrap();

        assert_eq!(
            providers_of(&report),
            [Provider::ClaudeCode, Provider::OpenCode, Provider::Omp]
        );
        assert_eq!(codes(&report), ["mcp.one_login"]);
        assert!(report.is_clean());
    }
    assert_eq!(server.browsers.get(), 1);
}

#[test]
fn an_unknown_provider_is_refused_before_the_login() {
    let (_guard, root) = hall(&["claude-code"], &linear());
    let server = fake(true, Some("rt"));

    let result = auth_in(
        &root,
        &input("linear", Some("bogus"), false, false),
        &server,
        prior_states,
    );

    assert!(result.is_err());
    assert_eq!(server.discoveries.get(), 0);
}

#[test]
fn a_login_with_no_refresh_token_warns_that_it_will_not_renew() {
    let (_guard, root) = hall(&["claude-code"], &linear());
    let server = fake(true, None);

    let report = auth_in(
        &root,
        &input("linear", None, false, false),
        &server,
        prior_states,
    )
    .unwrap();

    assert!(report.value.runs[0].authenticated);
    assert_eq!(codes(&report), ["mcp.no_refresh_token"]);
    assert!(
        report.warnings[0]
            .what
            .contains("one access-token lifetime")
    );
    assert!(!report.is_clean());
}

#[test]
fn slack_is_logged_in_once_through_claudes_partner_app_and_proxied_for_every_provider() {
    let (_guard, root) = hall(&THREE, &slack());
    let layout = Layout::at(root.clone());
    // Slack publishes neither a metadata document nor a registration endpoint.
    let server = fake(false, Some("rt"));

    let report = auth_in(
        &root,
        &input("slack", None, false, false),
        &server,
        prior_states,
    )
    .unwrap();

    assert_eq!(server.browsers.get(), 1);
    assert!(report.is_clean(), "{:?}", report.warnings);
    assert_eq!(
        serde_json::to_value(&report.value.runs[0]).unwrap()["preregistration"],
        serde_json::json!({ "partner_client": { "client_id": slack::PARTNER_CLIENT_ID } })
    );
    assert_eq!(
        oauth_client(&root).as_deref(),
        Some(slack::PARTNER_CLIENT_ID)
    );

    let token = mcp_tokens::read(&layout, "slack").unwrap().unwrap();
    assert_eq!(token.client_id, slack::PARTNER_CLIENT_ID);
    assert_eq!(token.client_secret, None);
    assert_eq!(token.auth_mode, AuthMode::None);
    assert_eq!(token.refresh_token.as_deref(), Some("rt"));

    assert_eq!(server.callback_port.get(), slack::CALLBACK_PORT);
    assert_eq!(*server.redirect_uri.borrow(), slack::REDIRECT_URI);
    assert!(
        server
            .auth_url
            .borrow()
            .contains("redirect_uri=http%3A%2F%2Flocalhost%3A3118%2Fcallback"),
        "{}",
        server.auth_url.borrow()
    );
    for provider in [Provider::ClaudeCode, Provider::OpenCode, Provider::Omp] {
        let config = crate::infra::fs::read_text(&layout.mcp_config(&provider))
            .unwrap()
            .unwrap();
        assert!(config.contains("acme-slack"), "{provider}: {config}");
        assert!(!config.contains("mcp.slack.com"), "{provider}: {config}");
    }
}

#[test]
fn a_second_slack_login_keeps_the_slack_callback() {
    let proxied = slack().oauth(McpOauth::public(slack::PARTNER_CLIENT_ID));
    let (_guard, root) = hall(&["claude-code"], &proxied);
    let server = fake(false, Some("rt"));

    auth_in(
        &root,
        &input("slack", None, false, true),
        &server,
        prior_states,
    )
    .unwrap();

    assert_eq!(server.callback_port.get(), slack::CALLBACK_PORT);
    assert_eq!(*server.redirect_uri.borrow(), slack::REDIRECT_URI);
}

#[test]
fn an_explicit_slack_client_keeps_ivars_default_callback() {
    let proxied = slack().oauth(McpOauth::public("custom-slack-client"));
    let (_guard, root) = hall(&["claude-code"], &proxied);
    let server = fake(false, Some("rt"));

    let report = auth_in(
        &root,
        &input("slack", None, false, true),
        &server,
        prior_states,
    )
    .unwrap();

    assert!(report.value.runs[0].authenticated);
    assert_eq!(oauth_client(&root).as_deref(), Some("custom-slack-client"));
    assert_eq!(
        mcp_tokens::read(&Layout::at(root), "slack")
            .unwrap()
            .unwrap()
            .client_id,
        "custom-slack-client"
    );
    assert_eq!(
        server.callback_port.get(),
        crate::infra::http_callback::OAUTH_CALLBACK_PORT
    );
    assert_eq!(
        *server.redirect_uri.borrow(),
        crate::infra::http_callback::OAUTH_REDIRECT_URI
    );
    assert!(
        server
            .auth_url
            .borrow()
            .contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A19876%2Fcallback")
    );
}

#[test]
fn a_server_that_is_not_slack_keeps_ivars_default_callback() {
    let (_guard, root) = hall(&["claude-code"], &linear());
    let server = fake(true, Some("rt"));

    auth_in(
        &root,
        &input("linear", None, false, false),
        &server,
        prior_states,
    )
    .unwrap();

    assert_eq!(
        server.callback_port.get(),
        crate::infra::http_callback::OAUTH_CALLBACK_PORT
    );
    assert_eq!(
        *server.redirect_uri.borrow(),
        crate::infra::http_callback::OAUTH_REDIRECT_URI
    );
}

// -- the fallback ----------------------------------------------------------

#[test]
fn a_server_offering_no_client_keeps_the_login_per_provider() {
    let (_guard, root) = hall(&["claude-code", "opencode"], &clientless());
    let layout = Layout::at(root.clone());
    let server = fake(false, Some("rt"));

    let report = auth_in(
        &root,
        &input("chat", Some("opencode"), false, false),
        &server,
        all_authenticated,
    )
    .unwrap();

    assert_eq!(providers_of(&report), [Provider::OpenCode]);
    assert_eq!(
        report.value.runs[0].auth_method,
        AuthMethod::AlreadyAuthenticated
    );
    assert_eq!(codes(&report), ["mcp.login_per_provider"]);
    assert!(report.warnings[0].what.contains("flow.no_client_id"));
    assert!(report.is_clean());
    assert_eq!(server.browsers.get(), 0);
    assert_eq!(oauth_client(&root), None);
    assert!(mcp_tokens::read(&layout, "chat").unwrap().is_none());
}

#[test]
fn a_discovery_failure_falls_back_for_a_server_with_no_oauth_block() {
    let (_guard, root) = hall(&["claude-code"], &clientless());
    let server = Fake {
        discovery_fails: true,
        ..fake(true, Some("rt"))
    };

    let report = auth_in(
        &root,
        &input("chat", None, false, false),
        &server,
        all_authenticated,
    )
    .unwrap();

    assert_eq!(
        report.value.runs[0].auth_method,
        AuthMethod::AlreadyAuthenticated
    );
    assert_eq!(codes(&report), ["mcp.login_per_provider"]);
    assert!(
        report.warnings[0]
            .what
            .contains("mcp_oauth.discover_unexpected_status")
    );
    assert!(report.is_clean());
    assert_eq!(server.browsers.get(), 0);
    assert_eq!(oauth_client(&root), None);
}

#[test]
fn a_discovery_failure_is_a_failure_for_a_server_with_an_oauth_block() {
    let proxied = linear().oauth(McpOauth::public("cid"));
    let (_guard, root) = hall(&["claude-code"], &proxied);
    let server = Fake {
        discovery_fails: true,
        ..fake(true, Some("rt"))
    };

    let failure = auth_in(
        &root,
        &input("linear", None, false, false),
        &server,
        prior_states,
    )
    .unwrap_err();

    assert_eq!(failure.code, "mcp_oauth.discover_unexpected_status");
}

#[cfg(unix)]
#[test]
fn a_local_failure_before_the_browser_is_a_failure_not_a_fallback() {
    use std::os::unix::fs::PermissionsExt;

    let (_guard, root) = hall(&["claude-code"], &linear());
    let server = fake(true, Some("rt"));
    // `ivar.json` cannot be replaced, so saving the client fails.
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o500)).unwrap();

    // Were it a fallback, the skip probe would make the run succeed.
    let result = auth_in(
        &root,
        &input("linear", None, false, false),
        &server,
        all_authenticated,
    );
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();

    assert!(result.is_err());
    assert_eq!(server.browsers.get(), 0);
    assert_eq!(oauth_client(&root), None);
}

#[test]
fn under_omp_a_server_offering_no_client_is_refused_as_before() {
    let (_guard, root) = hall(&["omp"], &clientless());
    let server = fake(false, Some("rt"));

    let failure = auth_in(
        &root,
        &input("chat", None, false, false),
        &server,
        none_probed,
    )
    .unwrap_err();

    assert_eq!(failure.code, "flow.no_client_id");
    assert_eq!(server.discoveries.get(), 1);
    assert_eq!(oauth_client(&root), None);
}

#[test]
fn all_providers_reports_the_omp_refusal_as_a_failed_leg() {
    let (_guard, root) = hall(&["omp"], &clientless());
    let server = fake(false, Some("rt"));

    let report = auth_in(
        &root,
        &input("chat", None, true, false),
        &server,
        none_probed,
    )
    .unwrap();

    let run = &report.value.runs[0];
    assert!(!run.authenticated);
    assert_eq!(run.auth_method, AuthMethod::InternalOAuthFlow);
    assert!(run.error.as_deref().unwrap().contains("oauth.client_id"));
    assert_eq!(
        codes(&report),
        ["mcp.provider_auth_failed", "mcp.login_per_provider"]
    );
    assert!(!report.is_clean());
}
