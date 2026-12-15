use serde::Serialize;
use std::io;

use super::{resolve_provider, resolve_server, server_credential_state};
use crate::action::{Ctx, discover_hall, read_manifest};
use crate::domain::mcp::{AuthRequirement, CredentialState, McpServerDef};
use crate::domain::provider::Provider;
use crate::error::{Outcome, Report, Warning, WriteHuman};

#[derive(Debug, Clone)]
pub struct StatusInput {
    pub server: Option<String>,
    pub provider: Option<String>,
    pub live: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StateSource {
    /// The hall's token store.
    Local,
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
            table.add_row(vec![
                row.server.as_str(),
                row.provider.id(),
                row.state.as_str(),
            ]);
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

/// One warning per server whose hall token needs attention: one token serves
/// every provider.
pub(crate) fn status_report(rows: Vec<StatusRow>) -> Report<StatusOutcome> {
    let mut warnings: Vec<Warning> = Vec::new();
    for row in &rows {
        if !row.state.needs_attention() {
            continue;
        }
        let (server, state) = (&row.server, row.state.as_str());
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
        warnings.push(Warning::new(
            "mcp.auth_needs_attention",
            server.clone(),
            what,
        ));
    }
    Report::with_warnings(StatusOutcome { rows }, warnings)
}

/// The state of every declared server's hall token, per listed provider.
/// `--live` changes nothing: every provider reaches the server through
/// `ivar mcp proxy`, so no provider's own store or CLI has a state to report.
pub fn status(ctx: &Ctx, input: &StatusInput) -> Outcome<StatusOutcome> {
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
    let rows = local_rows(
        manifest.name().as_str(),
        &servers,
        &providers,
        &|server, _, _| server_credential_state(&layout, server),
    );

    Ok(status_report(rows))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/mcp/status.rs"]
mod tests;
