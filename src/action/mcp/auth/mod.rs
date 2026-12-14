//! `ivar mcp auth <server-name>` — authenticate one of the hall's declared MCP
//! servers.
//!
//! # One login for a `url` server
//!
//! Find `server-name` in `ivar.json`'s `mcp` array; an unknown server is a
//! [`Failure`] that lists every declared name (`R-ERRORS`). A server with a
//! `url` then takes one login through ivar's own OAuth flow ([`single`]),
//! whatever providers the hall lists: discovery, pre-registration
//! ([`preregister_if_needed`]), browser, code exchange and the hall's token
//! file. `--provider` and `--all-providers` change nothing there; a failed
//! login is reported per listed provider under `--all-providers`.
//!
//! # The login per provider
//!
//! A server with no `oauth` block that refuses discovery, the client
//! registration or any client, and any server with no `url`, keeps a login per
//! provider: `--provider`, the hall's default, or — with `--all-providers` —
//! every entry in `providers.available`. The harness's own login command runs
//! through [`proc::inherit`]. `inherit` is not optional: the command prints a
//! URL and waits on a browser the user is watching. ivar registers no client
//! on this path. OMP has no login command, so it is refused with the flow's own
//! failure.
//!
//! # A registration is not an authentication (`R-HONEST`)
//!
//! [`ProviderRun`] reports pre-registration and login as two separate facts, and
//! [`WriteHuman`] never lets the first read like the second.
//!
//! Reaching `authenticated: true` used to mean only "the harness's exit
//! status was 0", and live execution found that is not enough on OpenCode:
//! `opencode mcp auth` exits `0` unconditionally — measured against a server
//! name that does not exist, and measured while it printed `Authentication
//! failed` to the terminal — while `claude mcp login` does exit non-zero on
//! failure (also measured). [`verify_authenticated`] is the fix: after a
//! zero exit, it checks the thing itself — [`providers::verify_authenticated`] for
//! OpenCode, a no-op for Claude Code, where the exit status already checked
//! by [`attempt`] is reliable. `authenticated: true` now means that check
//! passed, not merely that the child returned.
//!
//! # Skip what already holds a valid token
//!
//! Before any login, [`prior_states`] reads the credential state through
//! [`server_credential_state`]: the hall's token store for a proxied server,
//! the provider's own store otherwise. Only [`CredentialState::Authenticated`]
//! skips: the run is recorded as [`AuthMethod::AlreadyAuthenticated`] with
//! `authenticated: true` and no command, so it is a success. `expired`,
//! `missing` and `unknown` log in, and `--force` logs in without checking.
//!
//! Codex has no local source for its own store, so that state comes from one
//! `codex mcp list --json` ([`providers::live_states`]) per `auth` run, and a
//! probe failure counts as `unknown`. `claude mcp list` is not used: it
//! connects to every server and takes seconds. On macOS Claude Code's token is
//! in the Keychain, so its state stays `unknown` and it logs in.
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
//! (measured 2026-08-26). It is stored in local, gitignored
//! `.ivar/secrets/mcp.env` (`0600`) under the name [`secret_env_var`] builds,
//! and in the hall's token file of the server. It never reaches `ivar.json`
//! (which stores only `oauth.client_secret_env`, the variable's *name*) and
//! never [`AuthOutcome`] or any type reachable from it, since that struct is
//! `Serialize` and a `--json` run would print it verbatim.

use crate::action::Ctx;
use crate::domain::mcp::{CredentialState, McpServerDef};
use crate::domain::provider::Provider;
use crate::error::{Failure, Outcome};
use crate::harness::config;
use crate::providers;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

use std::collections::BTreeMap;

use super::super::{discover_hall, read_manifest};
use super::{resolve_provider, resolve_server, server_credential_state};

use flow::FlowFailure;

mod dispatch;
mod flow;
mod outcome;
mod per_provider;
mod preregister;
mod requirement;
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
/// disk, where a login may have just written an `oauth` block.
fn rematerialise_mcp(
    layout: &Layout,
    providers: impl IntoIterator<Item = Provider>,
) -> Result<(), Failure> {
    let Some(manifest) = Manifest::read(layout)? else {
        return Ok(());
    };
    for provider in providers {
        config::materialise_mcp(
            &layout.mcp_config(&provider),
            provider,
            manifest.mcp_servers(),
            manifest.name(),
        )?;
    }
    Ok(())
}

/// Authenticate `input.server`: once for every provider when ivar can log in
/// to it, per provider otherwise.
///
/// See the module doc comment for both paths and what each failure means.
pub fn auth(ctx: &Ctx, input: &AuthInput) -> Outcome<AuthOutcome> {
    auth_with(ctx, input, prior_states, flow::run_internal_flow_inner)
}

/// The credential state of each of `providers` for a server, read before any
/// login. Codex's own store has no local source, so it gets a live probe, run
/// once however many providers are asked about; a failed probe or a missing
/// entry is `unknown`.
fn prior_states(
    layout: &Layout,
    providers: &[Provider],
    materialised_name: &str,
    server: &McpServerDef,
) -> BTreeMap<Provider, CredentialState> {
    // A proxied server's token is the hall's: Codex has nothing to say about it.
    let codex_live = (!server.is_proxied() && providers.contains(&Provider::Codex))
        .then(|| providers::live_states(Provider::Codex, layout.root()));
    providers
        .iter()
        .map(|&provider| {
            let state = if provider == Provider::Codex && !server.is_proxied() {
                match &codex_live {
                    Some(Some(Ok(map))) => map
                        .get(materialised_name)
                        .copied()
                        .unwrap_or(CredentialState::Unknown),
                    _ => CredentialState::Unknown,
                }
            } else {
                // OMP is read through its per-hall credential id, the same one
                // `.omp/mcp.json` declares, so a skip matches the rendered config.
                server_credential_state(layout, server, provider, materialised_name)
            };
            (provider, state)
        })
        .collect()
}

/// The states that decide skipping: none under `--force`, which skips nothing.
fn skip_states(
    input: &AuthInput,
    probe: impl Fn(&Layout, &[Provider], &str, &McpServerDef) -> BTreeMap<Provider, CredentialState>,
    layout: &Layout,
    providers: &[Provider],
    materialised_name: &str,
    server: &McpServerDef,
) -> BTreeMap<Provider, CredentialState> {
    if input.force {
        BTreeMap::new()
    } else {
        probe(layout, providers, materialised_name, server)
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
    probe: impl Fn(&Layout, &[Provider], &str, &McpServerDef) -> BTreeMap<Provider, CredentialState>,
    login: impl Fn(
        &Layout,
        &Manifest,
        &McpServerDef,
        &str,
        Provider,
    ) -> Result<ProviderRun, FlowFailure>,
) -> Outcome<AuthOutcome> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;

    let server = resolve_server(&manifest, &input.server)?;
    // Resolved before anything runs, so a misspelt `--provider` is refused even
    // where the flag changes nothing.
    let provider = resolve_provider(&manifest, input.provider.as_deref())?;

    let mut refusal = None;
    if server.url.is_some() {
        let materialised_name = server.materialised_name(manifest.name());
        match single::log_in(
            &layout,
            &manifest,
            server,
            &materialised_name,
            input,
            &probe,
            login,
        )? {
            single::LogIn::Done(report) => return Ok(report),
            single::LogIn::Refused(failure) => refusal = Some(failure),
        }
    }

    let mut report = per_provider::log_in(
        &layout,
        &manifest,
        server,
        input,
        provider,
        probe,
        refusal.as_ref(),
    )?;
    if let Some(failure) = &refusal {
        report.warn(single::kept_per_provider(&server.name, failure.code));
    }
    Ok(report)
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/mcp/auth/support.rs"]
mod support;

#[cfg(test)]
#[path = "../../../../tests/unit/action/mcp/auth.rs"]
mod tests;
