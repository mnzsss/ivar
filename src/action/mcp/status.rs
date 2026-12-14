use camino::Utf8Path;
use serde::Serialize;
use std::collections::BTreeMap;
use std::io;

use super::{resolve_provider, resolve_server, server_credential_state};
use crate::action::{Ctx, discover_hall, read_manifest};
use crate::domain::mcp::{AuthRequirement, CredentialState, McpServerDef};
use crate::domain::provider::Provider;
use crate::error::{Failure, Outcome, Report, Warning, WriteHuman};
use crate::providers;

#[derive(Debug, Clone)]
pub struct StatusInput {
    pub server: Option<String>,
    pub provider: Option<String>,
    pub live: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StateSource {
    Local,
    Live,
}

#[derive(Debug, Clone, Serialize)]
pub struct StatusRow {
    pub server: String,
    pub materialised_name: String,
    pub provider: Provider,
    pub state: CredentialState,
    pub source: StateSource,
}

#[derive(Debug, Clone, Serialize)]
pub struct StatusOutcome {
    pub rows: Vec<StatusRow>,
}

impl WriteHuman for StatusOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        if self.rows.is_empty() {
            writeln!(w, "No MCP servers configured.")?;
            return Ok(());
        }

        let mut table = crate::infra::table::new(&["SERVER", "PROVIDER", "STATE (SOURCE)"]);
        for row in &self.rows {
            let state_desc = match row.source {
                StateSource::Local => row.state.as_str().to_owned(),
                StateSource::Live => format!("{} (live)", row.state.as_str()),
            };
            table.add_row(vec![row.server.as_str(), row.provider.id(), &state_desc]);
        }
        crate::infra::table::write(w, &table)
    }
}

pub(crate) fn local_rows(
    hall: &str,
    servers: &[&McpServerDef],
    providers: &[Provider],
    state_of: &dyn Fn(&McpServerDef, Provider, &str) -> CredentialState,
) -> Vec<StatusRow> {
    let mut rows = Vec::new();
    for server in servers {
        let materialised = format!("{hall}-{}", server.name);
        let req = server.auth_requirement();
        for &provider in providers {
            let state = match req {
                AuthRequirement::NotApplicable => CredentialState::NotApplicable,
                AuthRequirement::NotRequired => CredentialState::NotRequired,
                AuthRequirement::Required => state_of(server, provider, &materialised),
            };
            rows.push(StatusRow {
                server: server.name.clone(),
                materialised_name: materialised.clone(),
                provider,
                state,
                source: StateSource::Local,
            });
        }
    }
    rows
}

/// Whether `row` is of a server ivar holds the token of.
fn is_proxied_row(row: &StatusRow, servers: &[&McpServerDef]) -> bool {
    servers
        .iter()
        .any(|server| server.name == row.server && server.is_proxied())
}

/// Whether a harness has anything to say about `row`. A proxied server's entry
/// is a stdio command, so a harness would only report that the proxy started.
fn probeable(row: &StatusRow, servers: &[&McpServerDef]) -> bool {
    !matches!(
        row.state,
        CredentialState::NotApplicable | CredentialState::NotRequired
    ) && !is_proxied_row(row, servers)
}

pub(crate) fn apply_live(
    rows: &mut [StatusRow],
    live: &BTreeMap<Provider, BTreeMap<String, CredentialState>>,
    servers: &[&McpServerDef],
) {
    for row in rows.iter_mut() {
        if !probeable(row, servers) {
            continue;
        }
        if let Some(provider_entries) = live.get(&row.provider) {
            row.source = StateSource::Live;
            row.state = provider_entries
                .get(&row.materialised_name)
                .copied()
                .unwrap_or(CredentialState::Unknown);
        }
    }
}

pub(crate) fn status_report(
    rows: Vec<StatusRow>,
    servers: &[&McpServerDef],
) -> Report<StatusOutcome> {
    let mut warnings: Vec<Warning> = Vec::new();
    for row in &rows {
        if !row.state.needs_attention() {
            continue;
        }
        let (server, provider, state) = (&row.server, row.provider.id(), row.state.as_str());
        let (subject, what) = if is_proxied_row(row, servers) {
            // One hall token serves every provider, so one warning per server.
            if warnings.iter().any(|warning| warning.subject == *server) {
                continue;
            }
            let what = if row.state == CredentialState::Unknown {
                format!(
                    "`{server}`'s token in `.ivar/secrets/mcp-tokens/` could not be read; run `ivar mcp auth {server}` to replace it"
                )
            } else {
                format!("`{server}` is {state} in the hall; run `ivar mcp auth {server}`")
            };
            (server.clone(), what)
        } else {
            let what = if row.state != CredentialState::Unknown {
                format!(
                    "`{server}` is {state} for {provider}; run `ivar mcp auth {server} --provider {provider}`"
                )
            } else if row.provider.has_live_status() && row.source != StateSource::Live {
                format!(
                    "`{server}` could not be inspected locally for {provider}; run `ivar mcp status {server} --provider {provider} --live`"
                )
            } else {
                format!("`{server}` could not be inspected for {provider}")
            };
            (format!("{server}/{provider}"), what)
        };
        warnings.push(Warning::new("mcp.auth_needs_attention", subject, what));
    }
    Report::with_warnings(StatusOutcome { rows }, warnings)
}

/// What one harness CLI reports, by materialised server name; `None` for a
/// harness with no such command.
pub(crate) type LiveStates = Option<Result<BTreeMap<String, CredentialState>, Failure>>;

pub fn status(ctx: &Ctx, input: &StatusInput) -> Outcome<StatusOutcome> {
    status_with(ctx, input, &providers::live_states)
}

pub(crate) fn status_with(
    ctx: &Ctx,
    input: &StatusInput,
    live_states: &dyn Fn(Provider, &Utf8Path) -> LiveStates,
) -> Outcome<StatusOutcome> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;

    let servers: Vec<&McpServerDef> = if let Some(server_name) = &input.server {
        vec![resolve_server(&manifest, server_name)?]
    } else {
        manifest.mcp_servers().iter().collect()
    };

    let providers: Vec<Provider> = if let Some(provider_raw) = &input.provider {
        vec![resolve_provider(&manifest, Some(provider_raw))?]
    } else {
        manifest.providers().config_owners().collect()
    };
    let mut rows = local_rows(
        manifest.name().as_str(),
        &servers,
        &providers,
        &|server, provider, materialised| {
            server_credential_state(&layout, server, provider, materialised)
        },
    );

    if input.live {
        let mut live_map = BTreeMap::new();
        let needed_providers: std::collections::BTreeSet<Provider> = rows
            .iter()
            .filter(|r| probeable(r, &servers))
            .map(|r| r.provider)
            .collect();

        for provider in needed_providers {
            if let Some(result) = live_states(provider, layout.root()) {
                match result {
                    Ok(map) => {
                        live_map.insert(provider, map);
                    }
                    Err(_) => {
                        // Probe failure is not fatal: map fails closed per row
                        let mut map = BTreeMap::new();
                        for r in rows.iter().filter(|r| r.provider == provider) {
                            map.insert(r.materialised_name.clone(), CredentialState::Unknown);
                        }
                        live_map.insert(provider, map);
                    }
                }
            }
        }
        apply_live(&mut rows, &live_map, &servers);
    }

    Ok(status_report(rows, &servers))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/mcp/status.rs"]
mod tests;
