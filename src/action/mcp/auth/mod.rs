//! `ivar mcp auth <server-name>` — authenticate one of the hall's declared MCP
//! servers.
//!
//! # One login per hall
//!
//! Find `server-name` in `ivar.json`'s `mcp` array; an unknown server is a
//! [`Failure`] that lists every declared name (`R-ERRORS`). A server with a
//! `url` then takes one login through ivar's own OAuth flow ([`single`]),
//! whatever providers the hall lists: discovery, pre-registration
//! ([`preregister_if_needed`]), browser, code exchange and the hall's token
//! file. `--provider` and `--all-providers` change nothing there; a failed
//! login is reported per listed provider under `--all-providers`.
//!
//! No provider's own login command ever runs: every provider reaches the
//! server through `ivar mcp proxy`. A server that refuses discovery, the
//! client registration or any client is the failure `mcp.no_client`. A stdio
//! server needs no login: the proxy only starts its command.
//!
//! # A fixed key
//!
//! A server with no OAuth login takes a key instead: `--token-stdin` stores it
//! as the hall's token, with no discovery and no browser ([`key`]).
//!
//! # A registration is not an authentication (`R-HONEST`)
//!
//! [`ProviderRun`] reports pre-registration and login as two separate facts, and
//! [`WriteHuman`] never lets the first read like the second.
//!
//! # Skip what already holds a valid token
//!
//! Before any login, [`prior_states`] reads the credential state through
//! [`server_credential_state`]: the hall's token store. Only [`CredentialState::Authenticated`]
//! skips: the run is recorded as [`AuthMethod::AlreadyAuthenticated`] with
//! `authenticated: true` and no command, so it is a success. `expired`,
//! `missing` and `unknown` log in, and `--force` logs in without checking.
//!
//! Every provider reaches the server through `ivar mcp proxy`, so no
//! provider's own credential store is read: the hall's token is the only one.
//!
//! # Rejected: caching whether a server needs pre-registration
//!
//! [`figma::needs_preregistration`] is re-checked on every run rather than
//! remembered anywhere. The allowlist is Figma's, not `ivar`'s, and it can
//! change without notice (`R-CONTAINED`) — nothing here may assume today's
//! answer stays true tomorrow.
//!
//! # Rejected: OpenCode's own `mcp-auth.json` as the idempotency check
//!
//! An earlier version checked OpenCode's own credential store — did
//! it already have a usable client — before
//! registering. Measured on 2026-08-26: `opencode mcp auth` never reads that
//! store; it resolves its OAuth client from `opencode.json` only. A check
//! against a file the command never consults cannot protect anything, so
//! [`preregister_if_needed`] now checks the one place that actually reaches
//! the command: the manifest's own `McpServerDef.oauth`. See
//! `plans/ivar-mcp-auth/analysis.md`.
//!
//! # The client secret (`R-SECRET-HANDOFF`)
//!
//! A registration may return a `client_secret`, and Figma's token endpoint
//! requires it despite echoing `token_endpoint_auth_method: "none"`
//! (measured 2026-08-26). A client issued with a secret is this machine's: it
//! is stored in `.ivar/secrets/mcp-clients/<server>.json` (`0600`) and in the
//! hall's token file of the server, never in `ivar.json`. An older hall's
//! `oauth` block names its secret's variable in `.ivar/secrets/mcp.env`;
//! the first `ivar mcp auth` or `ivar sync` that finds
//! the secret moves the client to `mcp-clients/` and drops the block. The
//! secret never reaches [`AuthOutcome`] or any type reachable from it, since
//! that struct is `Serialize` and a `--json` run would print it verbatim.

use crate::action::Ctx;
use crate::domain::mcp::{CredentialState, McpServerDef};
use crate::domain::provider::Provider;
use crate::error::{Failure, Outcome, Warning};
use crate::infra::mcp_key;
use crate::infra::mcp_oauth::Deadline;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::mcp_tokens::validate_account_label;

use std::collections::BTreeMap;

use super::super::{discover_hall, read_manifest};
use super::{resolve_provider, resolve_server, server_credential_state};

use flow::FlowFailure;

mod flow;
mod key;
mod outcome;
mod preregister;
mod single;

pub use outcome::{AuthMethod, AuthOutcome, Preregistration, ProviderRun};

/// What `ivar mcp auth` needs.
#[derive(Debug, Clone)]
pub struct AuthInput {
    /// The server's name, as declared in `ivar.json`'s `mcp` array.
    pub server: String,
    /// The provider to authenticate against. `None` uses the hall's default.
    /// Mutually exclusive with `all_providers` — the CLI layer enforces this
    /// with `clap`'s `conflicts_with` before either ever reaches here.
    pub provider: Option<String>,
    /// Authenticate every provider in `providers.available`, sequentially
    /// (`R-ALL-SEQUENTIAL`), reporting each one's result even after an
    /// earlier one failed (`R-ALL-PARTIAL`).
    pub all_providers: bool,
    /// Run every login even for a provider that already holds a valid token.
    pub force: bool,
    /// A display alias for the account of this login. Needs `force` and a
    /// server with a `url`; with `token_stdin`, no `force`.
    pub account_label: Option<String>,
    /// Read a fixed key from stdin and store it instead of logging in.
    pub token_stdin: bool,
}

pub(super) fn provider_order(available: &[Provider]) -> Vec<Provider> {
    let mut order = Vec::with_capacity(available.len());
    if available.contains(&Provider::ClaudeCode) {
        order.push(Provider::ClaudeCode);
    }
    for &p in available {
        if p != Provider::ClaudeCode {
            order.push(p);
        }
    }
    order
}

/// Write the MCP config of each of `providers` from `ivar.json` as it is on
/// disk, where a login may have just written an `oauth` block. Returns a
/// warning for each file that could not be written.
fn rematerialise_mcp(
    layout: &Layout,
    providers: impl IntoIterator<Item = Provider>,
) -> Result<Vec<Warning>, Failure> {
    let Some(manifest) = Manifest::read(layout)? else {
        return Ok(Vec::new());
    };
    Ok(super::materialise(layout, &manifest, providers).1)
}

/// Authenticate `input.server`: one login through ivar's own OAuth flow for
/// every provider the hall lists; a stdio server needs none.
///
/// See the module doc comment for both paths and what each failure means.
pub fn auth(ctx: &Ctx, input: &AuthInput) -> Outcome<AuthOutcome> {
    if input.token_stdin {
        return key::store_key(ctx, input, key::read_stdin, |url, key| {
            mcp_key::check(url, key, &Deadline::after(mcp_key::KEY_CHECK_BUDGET))
        });
    }
    let label = input.account_label.as_deref();
    auth_with(
        ctx,
        input,
        prior_states,
        |layout, manifest, server, provider| {
            flow::run_internal_flow_inner(layout, manifest, server, provider, label)
        },
    )
}

/// The credential state of each of `providers` for a server, read before any
/// login: the hall's token, the same for every provider.
fn prior_states(
    layout: &Layout,
    providers: &[Provider],
    server: &McpServerDef,
) -> BTreeMap<Provider, CredentialState> {
    providers
        .iter()
        .map(|&provider| {
            let state = server_credential_state(layout, server);
            (provider, state)
        })
        .collect()
}

/// The states that decide skipping: none under `--force`, which skips nothing.
fn skip_states(
    input: &AuthInput,
    probe: impl Fn(&Layout, &[Provider], &McpServerDef) -> BTreeMap<Provider, CredentialState>,
    layout: &Layout,
    providers: &[Provider],
    server: &McpServerDef,
) -> BTreeMap<Provider, CredentialState> {
    if input.force {
        BTreeMap::new()
    } else {
        probe(layout, providers, server)
    }
}

/// Whether `provider` already holds a valid token, so its login can be skipped.
fn can_skip(states: &BTreeMap<Provider, CredentialState>, provider: Provider) -> bool {
    states.get(&provider) == Some(&CredentialState::Authenticated)
}

/// [`auth`] with the pre-login credential probe and the internal flow injected,
/// so tests run no process and no network. The probe is not called under
/// `--force`.
fn auth_with(
    ctx: &Ctx,
    input: &AuthInput,
    probe: impl Fn(&Layout, &[Provider], &McpServerDef) -> BTreeMap<Provider, CredentialState>,
    login: impl Fn(&Layout, &Manifest, &McpServerDef, Provider) -> Result<ProviderRun, FlowFailure>,
) -> Outcome<AuthOutcome> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;

    let server = resolve_server(&manifest, &input.server)?;
    // Resolved before anything runs, so a misspelt `--provider` is refused even
    // where the flag changes nothing.
    resolve_provider(&manifest, input.provider.as_deref())?;

    if let Some(label) = input.account_label.as_deref() {
        // Structural preconditions first, so the format check only speaks about
        // a label that could be used.
        if !input.force {
            return Err(Failure::blocked(
                "mcp.account_label_needs_force",
                "`--account-label` needs `--force`: a label belongs to a new login",
            )
            .expected("ivar mcp auth <server> --force --account-label <alias>"));
        }
        if server.url.is_none() {
            return Err(Failure::blocked(
                "mcp.account_label_stdio",
                format!(
                    "`{}` is a stdio server: it has no login to label",
                    server.name
                ),
            )
            .expected("a server declared with a `url`"));
        }
        validate_account_label(label)?;
    }
    if server.url.is_none() {
        // A stdio server has no login: the proxy only starts its command.
        return Ok(single::no_login_needed(&manifest, server));
    }
    single::log_in(&layout, &manifest, server, input, &probe, login)
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/mcp/auth/support.rs"]
mod support;

#[cfg(test)]
#[path = "../../../../tests/unit/action/mcp/auth.rs"]
mod tests;
