//! The one login of a `url` server: ivar's OAuth flow, once, whatever
//! providers the hall lists. The token goes to the hall's store and every
//! listed provider's MCP config is rendered again.
//!
//! A server that refuses discovery, the registration or any client is the
//! failure `mcp.no_client`: there is no login per provider to fall back to.
//! Every other failure keeps its own code: a [`Failure`], or with
//! `--all-providers` one failed [`ProviderRun`] per listed provider.

use std::collections::BTreeMap;

use crate::domain::mcp::{CredentialState, McpServerDef};
use crate::domain::provider::Provider;
use crate::error::{Failure, Report, Warning};
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::mcp_tokens;

use super::flow::FlowFailure;
use super::key::key_hint;
use super::outcome::all_providers_report;
use super::{
    AuthInput, AuthMethod, AuthOutcome, Preregistration, ProviderRun, can_skip, provider_order,
    rematerialise_mcp, skip_states,
};

/// Log in to `server` once for every provider the hall lists, or report them
/// all as already authenticated when the hall holds a usable token.
pub(super) fn log_in(
    layout: &Layout,
    manifest: &Manifest,
    server: &McpServerDef,
    input: &AuthInput,
    probe: impl Fn(&Layout, &[Provider], &McpServerDef) -> BTreeMap<Provider, CredentialState>,
    login: impl Fn(&Layout, &Manifest, &McpServerDef, Provider) -> Result<ProviderRun, FlowFailure>,
) -> Result<Report<AuthOutcome>, Failure> {
    let owners: Vec<Provider> = manifest.providers().config_owners().collect();
    let listed = provider_order(&owners);
    let stored = {
        let states = skip_states(input, probe, layout, &listed, server);
        listed.iter().all(|&provider| can_skip(&states, provider))
    };
    let default = manifest.providers().default_provider().config_owner();
    let flowed = if stored {
        None
    } else {
        match login(layout, manifest, server, default) {
            Ok(run) => Some(run),
            Err(FlowFailure {
                failure,
                falls_back,
            }) => {
                // One login for every provider: nothing to fall back to.
                if falls_back {
                    return Err(no_client(&server.name, &failure));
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

    let not_written = rematerialise_mcp(layout, listed)?;

    // One warning per failed run, none when the login worked.
    let mut report = all_providers_report(&server.name, runs);
    for warning in not_written {
        report.warn(warning);
    }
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
    Ok(report)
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

/// The refusals of a server that did not answer: nothing says what it takes.
const UNANSWERED: [&str; 4] = [
    "mcp_oauth.discover_server",
    "mcp_oauth.discover_metadata",
    "mcp_oauth.read_body",
    "mcp_oauth.register_client",
];

/// ivar could not start a login for `server`: `cause` is the flow's refusal.
fn no_client(server: &str, cause: &Failure) -> Failure {
    let failure = Failure::failed(
        "mcp.no_client",
        format!(
            "ivar could not log in to `{server}`: {}: {}",
            cause.code, cause.what
        ),
    )
    .expected("OAuth discovery and a client (local, CIMD or a registration)")
    .actual(cause.code.to_owned());
    if UNANSWERED.contains(&cause.code) {
        failure
    } else {
        failure.fix(key_hint(server))
    }
}

/// The report for a stdio server: no login, every listed provider served.
pub(super) fn no_login_needed(manifest: &Manifest, server: &McpServerDef) -> Report<AuthOutcome> {
    let owners: Vec<Provider> = manifest.providers().config_owners().collect();
    let runs = provider_order(&owners)
        .into_iter()
        .map(|provider| ProviderRun {
            provider,
            preregistration: Preregistration::NoAuthRequired,
            command: String::new(),
            auth_method: AuthMethod::AlreadyAuthenticated,
            authenticated: true,
            error: None,
        })
        .collect();
    all_providers_report(&server.name, runs)
}

/// A provider whose credential was already valid: no login ran, so there is
/// no command, and the leg counts as a success.
pub(super) fn skipped_run(provider: Provider) -> ProviderRun {
    ProviderRun {
        provider,
        preregistration: Preregistration::NotNeeded,
        command: String::new(),
        auth_method: AuthMethod::AlreadyAuthenticated,
        authenticated: true,
        error: None,
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/mcp/auth/single.rs"]
mod tests;
