use serde::Serialize;
use std::io;

use super::explain::{Diagnostic, Explainer, LastResult, ResultStatus};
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
    /// Add a `diagnostic` to every row.
    pub explain: bool,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<Box<Diagnostic>>,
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
        crate::infra::table::write(w, &table)?;
        for row in &self.rows {
            if let Some(diagnostic) = &row.diagnostic {
                write_diagnostic(w, row, diagnostic)?;
            }
        }
        Ok(())
    }
}

fn write_diagnostic(w: &mut impl io::Write, row: &StatusRow, d: &Diagnostic) -> io::Result<()> {
    let label = d.account.label.as_deref().unwrap_or("-");
    let profile = d.profile.name.as_deref().unwrap_or("-");
    writeln!(w, "\n{} ({})", row.server, row.provider.id())?;
    writeln!(w, "  origin:       {}", d.origin.kind.location())?;
    writeln!(
        w,
        "  profile:      {profile} (chosen by {})",
        d.profile.chosen_by.as_str()
    )?;
    writeln!(w, "  account:      {label} ({})", d.account.source.as_str())?;
    writeln!(w, "  transport:    {}", d.transport)?;
    writeln!(
        w,
        "  observed for: the {}, any provider",
        d.observation_scope.as_str()
    )?;
    writeln!(w, "  last result:  {}", result_text(&d.last_result))?;
    let success = d
        .last_success
        .at
        .map_or_else(|| "unknown".to_owned(), |at| format!("{at} (unix s)"));
    writeln!(w, "  last success: {success}")
}

fn result_text(result: &LastResult) -> String {
    let status = match result.status {
        ResultStatus::Success => "success",
        ResultStatus::Failure => "failure",
        ResultStatus::Unknown => "unknown",
        ResultStatus::Disabled => "disabled",
    };
    match (result.at, result.reason) {
        (Some(at), _) => format!("{status} at {at} (unix s)"),
        (None, Some(reason)) => format!("{status} ({reason})"),
        (None, None) => status.to_owned(),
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
                // No declared login, but a key may be stored for it.
                AuthRequirement::NotRequired => match state_of(server, provider, &materialised) {
                    CredentialState::Missing => CredentialState::NotRequired,
                    stored => stored,
                },
                AuthRequirement::Required => state_of(server, provider, &materialised),
            };
            rows.push(StatusRow {
                server: server.name.clone(),
                materialised_name: materialised.clone(),
                provider,
                state,
                source: StateSource::Local,
                diagnostic: None,
            });
        }
    }
    rows
}

/// One warning per server whose hall token needs attention: one token serves
/// every provider. A server of `servers` that declares no login may hold a key
/// or a login, so its warning names both commands.
pub(crate) fn status_report(
    rows: Vec<StatusRow>,
    servers: &[&McpServerDef],
) -> Report<StatusOutcome> {
    let mut warnings: Vec<Warning> = Vec::new();
    for row in &rows {
        if !row.state.needs_attention() {
            continue;
        }
        let (server, state) = (&row.server, row.state.as_str());
        if warnings.iter().any(|warning| warning.subject == *server) {
            continue;
        }
        let no_login = servers.iter().any(|declared| {
            declared.name == *server && declared.auth_requirement() == AuthRequirement::NotRequired
        });
        let or_key = if no_login {
            format!(" or `ivar mcp auth {server} --token-stdin`")
        } else {
            String::new()
        };
        let what = if row.state == CredentialState::Unknown {
            format!(
                "`{server}`'s token in `.ivar/secrets/mcp-tokens/` could not be read; run `ivar mcp auth {server}`{or_key} to replace it"
            )
        } else {
            format!("`{server}` is {state} in the hall; run `ivar mcp auth {server}`{or_key}")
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
    let mut rows = local_rows(
        manifest.name().as_str(),
        &servers,
        &providers,
        &|server, _, _| server_credential_state(&layout, server),
    );
    if input.explain {
        let explainer = Explainer::new(ctx, &layout, &manifest);
        for row in &mut rows {
            if let Some(server) = servers.iter().find(|s| s.name == row.server) {
                row.diagnostic = Some(Box::new(explainer.explain(server, row.provider)));
            }
        }
    }

    Ok(status_report(rows, &servers))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/mcp/status.rs"]
mod tests;
