//! The one login of a `url` server: ivar's OAuth flow, once, whatever
//! providers the hall lists. The token goes to the hall's store and every
//! listed provider's MCP config is rendered again.
//!
//! For a server with no `oauth` block, a server that refuses discovery, the
//! registration or any client is [`LogIn::Refused`], and the caller logs in
//! per provider. Every other failure is the command's: a [`Failure`], or with
//! `--all-providers` one failed [`ProviderRun`] per listed provider.

use std::collections::BTreeMap;

use crate::action::read_manifest;
use crate::domain::mcp::{CredentialState, McpServerDef};
use crate::domain::provider::Provider;
use crate::error::{Failure, Report, Warning};
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::mcp_tokens;

use super::dispatch::skipped_run;
use super::flow::FlowFailure;
use super::outcome::all_providers_report;
use super::{
    AuthInput, AuthMethod, AuthOutcome, Preregistration, ProviderRun, can_skip, flow,
    provider_order, skip_states,
};

/// What the single login came to.
pub(super) enum LogIn {
    /// It ran, or nothing had to.
    Done(Report<AuthOutcome>),
    /// ivar cannot start a login for this server: the flow's failure, for the
    /// login per provider to report.
    Refused(Failure),
}

/// Log in to `server` once for every provider the hall lists, or report them
/// all as already authenticated when the hall holds a usable token.
pub(super) fn log_in(
    layout: &Layout,
    manifest: &Manifest,
    server: &McpServerDef,
    materialised_name: &str,
    input: &AuthInput,
    probe: impl Fn(&Layout, &[Provider], &str, &McpServerDef) -> BTreeMap<Provider, CredentialState>,
    login: impl Fn(
        &Layout,
        &Manifest,
        &McpServerDef,
        &str,
        Provider,
    ) -> Result<ProviderRun, FlowFailure>,
) -> Result<LogIn, Failure> {
    let owners: Vec<Provider> = manifest.providers().config_owners().collect();
    let listed = provider_order(&owners);
    // Only a proxied server can be skipped: before that, a token in one
    // provider's store reaches no other provider.
    let stored = server.is_proxied() && {
        let states = skip_states(input, probe, layout, &listed, materialised_name, server);
        listed.iter().all(|&provider| can_skip(&states, provider))
    };
    let default = manifest.providers().default_provider().config_owner();
    let flowed = if stored {
        None
    } else {
        match login(layout, manifest, server, materialised_name, default) {
            Ok(run) => Some(run),
            Err(FlowFailure {
                failure,
                falls_back,
            }) => {
                // A server with the block, saved by this run or before it, is
                // proxied: there is no other login to fall back to.
                if falls_back && !is_proxied_now(layout, &server.name)? {
                    return Ok(LogIn::Refused(failure));
                }
                if !input.all_providers {
                    return Err(failure);
                }
                // One login, so every provider's run is this failure.
                Some(failed_run(default, failure.what))
            }
        }
    };
    let runs: Vec<ProviderRun> = listed
        .iter()
        .map(|&provider| match &flowed {
            Some(run) => ProviderRun {
                provider,
                ..run.clone()
            },
            None => skipped_run(provider),
        })
        .collect();

    render(layout, &listed)?;

    // One warning per failed run, none when the login worked.
    let mut report = all_providers_report(&server.name, runs);
    let unrenewable = flowed.as_ref().is_some_and(|run| run.authenticated)
        && mcp_tokens::read(layout, &server.name)?
            .is_some_and(|token| token.refresh_token.is_none());
    if unrenewable {
        report.warn(Warning::new(
            "mcp.no_refresh_token",
            server.name.clone(),
            format!(
                "`{0}` issued no refresh token: this login lasts one access-token lifetime; \
                 run `ivar mcp auth {0}` again when it expires",
                server.name
            ),
        ));
    }
    let no_auth = flowed
        .as_ref()
        .is_some_and(|run| matches!(run.preregistration, Preregistration::NoAuthRequired));
    if (input.provider.is_some() || input.all_providers) && !no_auth {
        report.warn(
            Warning::new(
                "mcp.one_login",
                server.name.clone(),
                format!(
                    "`{}` has one login, kept by ivar and shared by every provider: \
                     `--provider` and `--all-providers` change nothing",
                    server.name
                ),
            )
            .advisory(),
        );
    }
    Ok(LogIn::Done(report))
}

/// The single login's failure, as a failed run.
fn failed_run(provider: Provider, error: String) -> ProviderRun {
    ProviderRun {
        provider,
        preregistration: Preregistration::NotNeeded,
        command: String::new(),
        auth_method: AuthMethod::InternalOAuthFlow,
        authenticated: false,
        error: Some(error),
    }
}

/// Write every listed provider's MCP config again. The flow may have just
/// written the `oauth` block, so each render reads the manifest from disk.
fn render(layout: &Layout, providers: &[Provider]) -> Result<(), Failure> {
    for &provider in providers {
        flow::rematerialise_mcp(layout, provider)?;
    }
    Ok(())
}

/// Whether `ivar.json` as it is now gives the server an `oauth` block: the
/// failed flow's pre-registration may have just written it.
fn is_proxied_now(layout: &Layout, name: &str) -> Result<bool, Failure> {
    Ok(read_manifest(layout)?
        .mcp_servers()
        .iter()
        .any(|server| server.name == name && server.is_proxied()))
}

/// The notice of a run that fell back to the login per provider; `reason` is
/// the code of the flow's failure.
pub(super) fn kept_per_provider(server: &str, reason: &str) -> Warning {
    Warning::new(
        "mcp.login_per_provider",
        server,
        format!("`{server}` keeps a login per provider: ivar could not log in to it (`{reason}`)"),
    )
    .advisory()
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/mcp/auth/single.rs"]
mod tests;
