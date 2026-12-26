//! `ivar mcp remove` — drop a declared MCP server from `ivar.json`, harness configs and stored secrets.

use std::io;

use serde::Serialize;

use crate::action::{Ctx, discover_hall, read_manifest};
use crate::domain::mcp::McpServerDef;
use crate::error::{Outcome, Report, WriteHuman};
use crate::store::manifest::Manifest;
use crate::store::mcp_clients;
use crate::store::mcp_health;
use crate::store::mcp_secrets::{Change, McpSecrets};
use crate::store::mcp_tokens;

/// Input arguments for removing an MCP server.
#[derive(Debug, Clone)]
pub struct RemoveInput {
    /// The declared server's name.
    pub name: String,
}

/// Result of removing an MCP server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpRemoved {
    pub name: String,
    /// The env var name whose stored value was deleted — never the value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret_removed: Option<String>,
    /// Whether the token ivar stored for the server was deleted.
    pub token_removed: bool,
    /// Whether this machine's OAuth client for the server was deleted.
    pub client_removed: bool,
    pub providers: Vec<String>,
}

impl WriteHuman for McpRemoved {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(
            w,
            "Removed MCP server `{}` from: {}.",
            self.name,
            super::describe_providers(&self.providers)
        )?;
        if let Some(var) = &self.secret_removed {
            writeln!(w, "Deleted its client secret `{var}`.")?;
        }
        if self.token_removed {
            writeln!(w, "Deleted the token ivar stored for it.")?;
        }
        if self.client_removed {
            writeln!(w, "Deleted this machine's OAuth client.")?;
        }
        writeln!(
            w,
            "Tokens the providers stored for this server (in their own credential stores) were left there."
        )
    }
}

/// Remove a declared MCP server and materialise harness configs without it.
pub fn remove(ctx: &Ctx, input: &RemoveInput) -> Outcome<McpRemoved> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;
    let removed = super::resolve_server(&manifest, &input.name)?;
    let secrets = McpSecrets::read(&layout)?;
    let servers: Vec<McpServerDef> = manifest
        .mcp_servers()
        .iter()
        .filter(|s| s.name != input.name)
        .cloned()
        .collect();
    let orphan = super::orphan_secret(removed, &servers, &secrets);
    let updated = manifest.with_mcp_servers(servers)?;
    // Before the manifest write: once the server is undeclared, `remove` cannot
    // be run again, and a later server of the same name and URL would be sent
    // the token.
    let token_removed = mcp_tokens::remove(&layout, &input.name)?;
    let client_removed = mcp_clients::remove(&layout, &input.name)?;
    mcp_health::forget_server(&layout, &input.name)?;
    Manifest::write(&layout, &updated)?;
    let (providers, warnings) = super::materialise_all(&layout, &updated);
    let secret_removed = match orphan {
        Some(var) => (secrets.remove_and_write(&layout, &var)? == Change::Updated).then_some(var),
        None => None,
    };
    let removed = McpRemoved {
        name: input.name.clone(),
        secret_removed,
        token_removed,
        client_removed,
        providers,
    };
    Ok(Report::with_warnings(removed, warnings))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/mcp/remove.rs"]
mod tests;
