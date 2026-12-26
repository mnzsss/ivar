//! Internal OAuth flow, owned entirely by Ivar.
//!
//! `ivar mcp auth` runs it once for a `url` server, whatever providers the
//! hall lists, and keeps the token in the hall. Failures raised here are keyed
//! `flow.*` — the flow is generic, and only the Figma exception in
//! `infra::figma` raises `figma.*`.
//!
//! 1. **Endpoint discovery** — \[`mcp_oauth::discover_oauth_endpoints`\]. A
//!    server that challenges nothing is asked for its well-known metadata.
//! 2. **Pre-registration** — reuse [`preregister_if_needed`] for
//!    client_id / client_secret.
//! 3. **PKCE + state** — [`oauth::pkce_pair`] and [`oauth::state`].
//! 4. **Listener** — bind the client's loopback callback before printing the URL.
//! 5. **Print URL** — authorization URL for manual browser opening.
//! 6. **Wait for callback** — validate state, receive code.
//! 7. **Code exchange** — [`oauth::exchange_code`]. A confidential client the
//!    server answers `invalid_client` for is replaced once by a client
//!    registered for this machine, and steps 3–7 run again.
//! 8. **Persist** — [`mcp_tokens::write`], the hall's token file of the
//!    server, replacing any existing one.
//! 9. **Verify** — read it back.
//!
//! Failure at any step before 8 leaves the token store unchanged
//! (`R-ATOMIC`). `Ctrl+C` terminates the process; the OS releases the
//! loopback socket; no partial token is written, and the `oauth` block with
//! every provider's config, saved at step 2, stays.
//!
//! # Module boundaries
//!
//! `action` may import `domain`, `infra`, `harness`, and `store`. This
//! module reaches into all four layers for the orchestration steps.

use std::io::{self, Write};
use std::time::Duration;

use crate::domain::mcp::McpServerDef;
use crate::error::Failure;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::mcp_tokens::{self, McpToken};

use super::preregister::{Preregistered, preregister_if_needed};
use super::{AuthMethod, Preregistration, ProviderRun};

use crate::infra::http_callback::{
    AuthorizationCode, CallbackServer, OAUTH_CALLBACK_PORT, OAUTH_REDIRECT_URI,
};
use crate::infra::mcp_oauth::{self, Deadline, DiscoveryOutcome, OAuthEndpoints};
use crate::infra::oauth::{self, AuthMode, Tokens};
use crate::infra::slack;

/// A failed registration's `actual`, followed by the refusal that led to it.
fn after_refused_client(actual: Option<String>, refusal: &str) -> String {
    let refused = format!("the token endpoint refused this machine's client: {refusal}");
    match actual {
        Some(actual) => format!("{actual}, after {refused}"),
        None => refused,
    }
}

/// How long to wait for the OAuth callback before giving up.
const CALLBACK_TIMEOUT: Duration = Duration::from_secs(120);

/// The default redirect URI — must match the one registered with Figma and the one
/// `opencode.json`'s `oauth.redirectUri` declares, which is exactly why it is
/// one shared constant beside the listener rather than a local copy.
const REDIRECT_URI: &str = OAUTH_REDIRECT_URI;

/// The redirect URI and loopback port for a server's login.
fn callback_for(client_id: &str) -> (&'static str, u16) {
    if client_id == slack::PARTNER_CLIENT_ID {
        (slack::REDIRECT_URI, slack::CALLBACK_PORT)
    } else {
        (REDIRECT_URI, OAUTH_CALLBACK_PORT)
    }
}

pub(super) fn bind_callback(
    state: &str,
    redirect_uri: &str,
    port: u16,
    timeout: Duration,
) -> Result<CallbackServer, Failure> {
    if redirect_uri == slack::REDIRECT_URI {
        CallbackServer::bind_localhost(state, timeout, port)
    } else {
        CallbackServer::bind_port(state, timeout, port)
    }
}

/// The label used in `ProviderRun::command` for the internal flow, since
/// there is no child process command to display.
const INTERNAL_FLOW_LABEL: &str = "ivar oauth";

pub(super) trait FlowOps {
    fn provider(&self) -> crate::domain::provider::Provider;
    /// The alias the user gave for this login, when any.
    fn account_label(&self) -> Option<&str> {
        None
    }
    fn preregister(
        &self,
        server: &McpServerDef,
        endpoints: &OAuthEndpoints,
    ) -> Result<Preregistered, FlowFailure>;
    /// A new client for this machine, after the server refused the one it had.
    fn register_local(
        &self,
        server: &McpServerDef,
        endpoints: &OAuthEndpoints,
    ) -> Result<Preregistered, FlowFailure>;
    fn discover(&self, url: &str) -> Result<DiscoveryOutcome, Failure>;
    fn discover_unchallenged(&self, url: &str) -> Result<OAuthEndpoints, Failure>;
    fn bind(&self, state: &str, redirect_uri: &str, port: u16) -> Result<CallbackServer, Failure>;
    fn output_url(&self, url: &str);
    fn wait_code(&self, listener: CallbackServer) -> Result<AuthorizationCode, Failure>;
    #[allow(clippy::too_many_arguments)]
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
    ) -> Result<Tokens, Failure>;
    fn write(&self, server: &str, token: &McpToken) -> Result<(), Failure>;
    fn verify(&self, server: &str) -> Result<bool, Failure>;
}

struct RealFlowOps {
    layout: Layout,
    manifest: Manifest,
    provider: crate::domain::provider::Provider,
    account_label: Option<String>,
    /// Shared by both discovery steps.
    deadline: Deadline,
}

impl RealFlowOps {
    fn new(
        layout: &Layout,
        manifest: &Manifest,
        provider: crate::domain::provider::Provider,
        account_label: Option<&str>,
    ) -> Self {
        Self {
            layout: layout.clone(),
            manifest: manifest.clone(),
            provider,
            account_label: account_label.map(str::to_owned),
            deadline: Deadline::after(mcp_oauth::DISCOVERY_BUDGET),
        }
    }
}

impl FlowOps for RealFlowOps {
    fn account_label(&self) -> Option<&str> {
        self.account_label.as_deref()
    }
    fn provider(&self) -> crate::domain::provider::Provider {
        self.provider
    }
    fn preregister(
        &self,
        server: &McpServerDef,
        endpoints: &OAuthEndpoints,
    ) -> Result<Preregistered, FlowFailure> {
        preregister_if_needed(
            &self.layout,
            &self.manifest,
            self.provider,
            server,
            Some(endpoints),
        )
    }
    fn register_local(
        &self,
        server: &McpServerDef,
        endpoints: &OAuthEndpoints,
    ) -> Result<Preregistered, FlowFailure> {
        super::preregister::register_local(&self.layout, server, Some(endpoints))
    }
    fn discover(&self, url: &str) -> Result<DiscoveryOutcome, Failure> {
        mcp_oauth::discover_oauth_endpoints(url, &self.deadline)
    }
    fn discover_unchallenged(&self, url: &str) -> Result<OAuthEndpoints, Failure> {
        mcp_oauth::discover_unchallenged_endpoints(url, &self.deadline)
    }
    fn bind(&self, state: &str, redirect_uri: &str, port: u16) -> Result<CallbackServer, Failure> {
        bind_callback(state, redirect_uri, port, CALLBACK_TIMEOUT)
    }
    fn output_url(&self, url: &str) {
        if let Err(e) = crate::infra::browser::open(url) {
            let _ = writeln!(io::stderr().lock(), "Could not open a browser: {e}");
        }
        let is_tty = crate::infra::term::is_tty(crate::infra::term::Stream::Stderr);
        let rendered = render_url(url, is_tty);
        let _ = writeln!(
            io::stderr().lock(),
            "Open this URL to authenticate:\n\n  {rendered}\n"
        );
    }
    fn wait_code(&self, listener: CallbackServer) -> Result<AuthorizationCode, Failure> {
        listener.wait()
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
        oauth::exchange_code(
            endpoint,
            code,
            redirect_uri,
            &oauth::CodeVerifier(verifier.to_owned()),
            id,
            secret,
            mode,
            resource,
        )
    }
    fn write(&self, server: &str, token: &McpToken) -> Result<(), Failure> {
        mcp_tokens::write(&self.layout, server, token)
    }
    fn verify(&self, server: &str) -> Result<bool, Failure> {
        Ok(mcp_tokens::read(&self.layout, server)?.is_some())
    }
}

/// Why the flow failed. `falls_back` marks what the server refused to give
/// (discovery, a client registration, any client at all): no provider's own
/// login runs instead, so it is reported as `mcp.no_client`. A local failure,
/// or anything else, is reported as itself.
#[derive(Debug)]
pub(super) struct FlowFailure {
    pub(super) failure: Failure,
    pub(super) falls_back: bool,
}

impl FlowFailure {
    pub(super) fn refusal(failure: Failure) -> Self {
        Self {
            failure,
            falls_back: true,
        }
    }
}

impl From<Failure> for FlowFailure {
    fn from(failure: Failure) -> Self {
        Self {
            failure,
            falls_back: false,
        }
    }
}

pub(super) fn run_internal_flow_inner(
    layout: &Layout,
    manifest: &Manifest,
    server: &McpServerDef,
    provider: crate::domain::provider::Provider,
    account_label: Option<&str>,
) -> Result<ProviderRun, FlowFailure> {
    let ops = RealFlowOps::new(layout, manifest, provider, account_label);
    run_internal_flow_pipeline(&ops, server)
}

pub(super) fn render_url(url: &str, tty: bool) -> String {
    if tty {
        format!("\x1b]8;;{url}\x1b\\{url}\x1b]8;;\x1b\\")
    } else {
        url.to_owned()
    }
}

/// The `scope` parameter for the authorization request, space-delimited per
/// RFC 6749 §3.3: the challenge's `scope`, else the resource's scopes, else
/// the issuer's (the MCP specification's order, plus the issuer as last
/// resort), and `offline_access` when the issuer advertises it.
///
/// Every listed scope is sent: only the first would mint a token narrower
/// than the server offers, a failure that does not show at login.
///
/// `None` when no source lists anything — an empty `scope=` is a request, not
/// an absence.
pub(super) fn scope_parameter(endpoints: &OAuthEndpoints) -> Option<String> {
    const OFFLINE: &str = "offline_access";
    let joined = |scopes: &Option<Vec<String>>| {
        scopes
            .as_ref()
            .filter(|scopes| !scopes.is_empty())
            .map(|scopes| scopes.join(" "))
    };
    let mut scope = endpoints
        .challenge_scope
        .clone()
        .filter(|scope| !scope.is_empty())
        .or_else(|| joined(&endpoints.resource_scopes))
        .or_else(|| joined(&endpoints.scopes_supported))?;
    if endpoints
        .scopes_supported
        .iter()
        .flatten()
        .any(|s| s == OFFLINE)
        && !scope.split_whitespace().any(|s| s == OFFLINE)
    {
        scope.push(' ');
        scope.push_str(OFFLINE);
    }
    Some(scope)
}

pub(super) fn run_internal_flow_pipeline(
    ops: &dyn FlowOps,
    server: &McpServerDef,
) -> Result<ProviderRun, FlowFailure> {
    let server_url = server.url.as_deref().ok_or_else(|| {
        Failure::blocked(
            "flow.no_server_url",
            "internal OAuth flow requires a server URL for endpoint discovery",
        )
    })?;

    // Step 1: Discover endpoints
    let endpoints = match ops.discover(server_url).map_err(FlowFailure::refusal)? {
        DiscoveryOutcome::Endpoints(endpoints) => endpoints,
        // A server may answer `initialize` and still want a login for its
        // tools, so its well-known metadata decides.
        DiscoveryOutcome::NoAuthRequired => match ops.discover_unchallenged(server_url) {
            Ok(endpoints) => endpoints,
            // A login was found and refused: not the same as none to find.
            Err(cause) if cause.code == "mcp_oauth.endpoint_refused" => {
                return Err(FlowFailure::refusal(cause));
            }
            // The proxy demands a stored token for a server with an `oauth`
            // block or `auth: oauth`, so there is a login to complete.
            Err(cause) if server.declares_login() => {
                return Err(no_login_found(&server.name, &cause).into());
            }
            // Only an absent document says so: a 200 that is something else
            // is metadata ivar could not read.
            Err(cause) if cause.code == "mcp_oauth.discover_resource_metadata" => {
                return Ok(ProviderRun {
                    provider: ops.provider(),
                    preregistration: Preregistration::NoAuthRequired,
                    auth_method: AuthMethod::InternalOAuthFlow,
                    command: INTERNAL_FLOW_LABEL.to_owned(),
                    authenticated: true,
                    error: None,
                });
            }
            Err(cause) => return Err(FlowFailure::refusal(cause)),
        },
    };

    // Step 2: Pre-register
    let mut preregistered = ops.preregister(server, &endpoints)?;

    // Steps 3-7
    let Login {
        tokens,
        client_id,
        client_secret,
    } = match login_once(ops, server, &endpoints, &preregistered) {
        Err(refused)
            if preregistered.auth_mode != AuthMode::None
                && oauth::is_invalid_client(&refused.failure) =>
        {
            // The server no longer knows this client: get one for this
            // machine and log in once more (`R-RETRY-INVALID-CLIENT`).
            preregistered = ops
                .register_local(server, &endpoints)
                .map_err(|mut failed| {
                    let actual = failed.failure.actual.take();
                    failed.failure.actual =
                        Some(after_refused_client(actual, &refused.failure.what));
                    failed
                })?;
            login_once(ops, server, &endpoints, &preregistered)?
        }
        other => other?,
    };

    // Step 8: Persist, under the manifest name: the hall's store is not shared
    // with other halls, so it needs no materialised name.
    let token = McpToken {
        server_url: server_url.to_owned(),
        token_endpoint: endpoints.token_endpoint,
        resource: endpoints.resource,
        client_id,
        client_secret,
        auth_mode: preregistered.auth_mode,
        access_token: tokens.access_token,
        refresh_token: tokens.refresh_token,
        expires_at: tokens.expires_at,
        // A new login replaces the previous label, even with none.
        account_label: ops.account_label().map(str::to_owned),
        login_id: Some(mcp_tokens::LoginId::generate()),
    };
    store_token(ops, &server.name, &token)?;

    Ok(ProviderRun {
        provider: ops.provider(),
        preregistration: preregistered.report,
        auth_method: AuthMethod::InternalOAuthFlow,
        command: INTERNAL_FLOW_LABEL.to_owned(),
        authenticated: true,
        error: None,
    })
}

/// What one login round (steps 3-7) produced, for step 8.
struct Login {
    tokens: Tokens,
    client_id: String,
    client_secret: Option<String>,
}

/// Steps 3-7 with the client step 2 resolved: PKCE, listener, URL, callback
/// and code exchange.
fn login_once(
    ops: &dyn FlowOps,
    server: &McpServerDef,
    endpoints: &OAuthEndpoints,
    preregistered: &Preregistered,
) -> Result<Login, FlowFailure> {
    // Extract client_id and secret
    let client_id = preregistered.client_id.clone().ok_or_else(|| {
        FlowFailure::refusal(
            Failure::blocked(
                "flow.no_client_id",
                format!(
                    "`{}` offers no way for ivar to identify itself: register a public client \
                     with redirect URI {REDIRECT_URI} on the server and declare its id as \
                     `oauth.client_id` for `{}` in ivar.json",
                    server.name, server.name
                ),
            )
            .expected(
                "client_id_metadata_document_supported, a registration_endpoint, or oauth.client_id",
            )
            .actual("no client_id metadata document support and no registration_endpoint"),
        )
    })?;
    let client_secret = if preregistered.auth_mode == AuthMode::None {
        None
    } else {
        Some(preregistered.secret.clone().ok_or_else(|| {
            Failure::blocked(
                "flow.no_client_secret",
                "internal OAuth flow requires a client secret from pre-registration",
            )
        })?)
    };
    let (verifier, challenge) = oauth::pkce_pair();
    let state = oauth::state();

    // Step 4: Bind listener
    let (redirect_uri, callback_port) = callback_for(&client_id);
    let listener = ops.bind(&state.0, redirect_uri, callback_port)?;

    // Step 5: Print URL
    let scope = scope_parameter(endpoints);
    let auth_url = oauth::authorize_url(
        &endpoints.authorization_endpoint,
        &client_id,
        redirect_uri,
        &state,
        &challenge,
        endpoints.resource.as_deref(),
        scope.as_deref(),
    );
    ops.output_url(&auth_url);

    // Step 6: Wait for callback
    let code = ops.wait_code(listener)?;

    // Step 7: Exchange code
    let tokens = ops.exchange(
        &endpoints.token_endpoint,
        &code.0,
        redirect_uri,
        &verifier.0,
        &client_id,
        client_secret.as_deref(),
        preregistered.auth_mode,
        endpoints.resource.as_deref(),
    )?;
    Ok(Login {
        tokens,
        client_id,
        client_secret,
    })
}

fn no_login_found(server: &str, cause: &Failure) -> Failure {
    Failure::failed(
        "flow.no_login_challenge",
        format!(
            "the server asked for no login, but `{server}` has an `oauth` block in ivar.json \
             and ivar found nowhere to log in ({}: {}); if the server needs no login, remove \
             the block",
            cause.code, cause.what
        ),
    )
    .expected("OAuth metadata at the server's well-known locations")
}

/// Steps 8 and 9: store the token and read it back.
fn store_token(ops: &dyn FlowOps, server: &str, token: &McpToken) -> Result<(), Failure> {
    ops.write(server, token)?;
    if ops.verify(server)? {
        return Ok(());
    }
    Err(Failure::failed(
        "flow.verify_failed",
        "token exchange succeeded but no token was stored",
    )
    .expected("a stored token for the server after the write")
    .actual("no token file"))
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/mcp/auth/flow.rs"]
mod tests;
