//! The login per provider, for a server with no `url` or one ivar cannot
//! start a login for.
//!
//! # `--all-providers` runs sequentially, never concurrently (`R-ALL-SEQUENTIAL`)
//!
//! Both harnesses' login commands take over the whole terminal and wait on a
//! browser. Two running at once would fight over the same terminal and the
//! same default browser tab. [`run_provider`] is called once per provider, in
//! a plain sequential loop over `providers.available`, and the next provider
//! does not start until the one before it returns.
//!
//! # Partial failure is not success (`R-ALL-PARTIAL`)
//!
//! `--all-providers` attempts *every* provider even after one fails: each
//! attempt becomes one [`ProviderRun`], and each failed one a warning, so the
//! binary exits `1`. The single-provider path keeps the stricter contract: a
//! dispatch failure there is a hard [`Failure`] (exit `2`).

use std::collections::BTreeMap;

use crate::domain::mcp::{CredentialState, McpServerDef};
use crate::domain::provider::Provider;
use crate::error::{Failure, Outcome, Report};
use crate::providers;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

use super::dispatch::{run_provider, skipped_run, try_run_provider};
use super::outcome::{all_providers_report, dropped_grants};
use super::requirement::record_auth_requirement;
use super::{AuthInput, AuthOutcome, ProviderRun, can_skip, provider_order, skip_states};

/// Log in under `provider`, or under every listed one with `--all-providers`.
/// `refusal` is the internal flow's failure, which a provider that logs in
/// through that flow answers with.
pub(super) fn log_in(
    layout: &Layout,
    manifest: &Manifest,
    server: &McpServerDef,
    input: &AuthInput,
    provider: Provider,
    probe: impl Fn(&Layout, &[Provider], &str, &McpServerDef) -> BTreeMap<Provider, CredentialState>,
    refusal: Option<&Failure>,
) -> Outcome<AuthOutcome> {
    // The materialised name is what actually runs — the provider's login
    // command and its own credential store — while `AuthOutcome.server`
    // below keeps the canonical name the operator typed.
    let materialised_name = server.materialised_name(manifest.name());

    if input.all_providers {
        let owners: Vec<Provider> = manifest.providers().config_owners().collect();
        let ordered = provider_order(&owners);
        let states = skip_states(input, &probe, layout, &ordered, &materialised_name, server);
        let runs: Vec<ProviderRun> = ordered
            .iter()
            .map(|&provider| {
                if can_skip(&states, provider) {
                    skipped_run(provider)
                } else {
                    run_provider(layout, server, &materialised_name, provider, refusal)
                }
            })
            .collect();
        let ran = runs.len();

        let recorded = record_auth_requirement(
            layout,
            &runs,
            server,
            &materialised_name,
            providers::credential_state,
        );
        let mut report = all_providers_report(&server.name, runs);
        report.warnings.extend(recorded);

        if ran >= 2 {
            let server_url = server.url.as_deref().unwrap_or_default();
            let after = states_after(layout, &owners, &materialised_name, server_url);
            for warning in dropped_grants(&server.name, &report.value.runs, &after) {
                report.warn(warning);
            }
        }

        return Ok(report);
    }

    let states = skip_states(
        input,
        &probe,
        layout,
        &[provider],
        &materialised_name,
        server,
    );
    let run = if can_skip(&states, provider) {
        skipped_run(provider)
    } else {
        try_run_provider(layout, server, &materialised_name, provider, refusal)?
    };
    let runs = vec![run];
    let recorded = record_auth_requirement(
        layout,
        &runs,
        server,
        &materialised_name,
        providers::credential_state,
    );
    Ok(Report::with_warnings(
        AuthOutcome {
            server: server.name.clone(),
            runs,
        },
        recorded.into_iter().collect(),
    ))
}

/// Each provider's state once every leg has run, to spot a grant that a later
/// login revoked.
fn states_after(
    layout: &Layout,
    owners: &[Provider],
    materialised_name: &str,
    server_url: &str,
) -> BTreeMap<Provider, CredentialState> {
    let mut after = BTreeMap::new();
    for &p in owners {
        match p {
            Provider::ClaudeCode | Provider::OpenCode | Provider::Codex | Provider::T3 => {
                if let Some(Ok(map)) = providers::live_states(p, layout.root())
                    && let Some(&st) = map.get(materialised_name)
                {
                    after.insert(p, st);
                }
            }
            Provider::Omp => {
                let st = providers::credential_state(p, materialised_name, server_url);
                after.insert(p, st);
            }
        }
    }
    after
}
