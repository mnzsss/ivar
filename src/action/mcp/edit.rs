//! `ivar mcp edit` — replace a declared MCP server's definition and rematerialise harness configs.

use std::io;

use serde::Serialize;

use super::describe_target;
use crate::action::{Ctx, discover_hall, read_manifest};
use crate::domain::mcp::McpServerDef;
use crate::error::{Outcome, Report, WriteHuman};
use crate::store::manifest::Manifest;
use crate::store::mcp_clients;
use crate::store::mcp_health;
use crate::store::mcp_secrets::{Change, McpSecrets};
use crate::store::mcp_tokens;

/// Input arguments for editing an MCP server.
#[derive(Debug, Clone)]
pub struct EditInput {
    /// The declared server's name.
    pub name: String,
    /// The new HTTP(S) URL.
    pub url: Option<String>,
    /// The executable of a stdio (`local`) server.
    pub command: Option<String>,
    /// Arguments for `command`.
    pub args: Vec<String>,
}

/// Result of editing an MCP server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpEdited {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    pub changed: bool,
    pub oauth_dropped: bool,
    /// The env var name whose stored value was deleted — never the value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret_removed: Option<String>,
    /// Whether this machine's OAuth client for the server was deleted.
    pub client_removed: bool,
    pub providers: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

impl McpEdited {
    fn from_def(
        def: &McpServerDef,
        changed: bool,
        oauth_dropped: bool,
        secret_removed: Option<String>,
        client_removed: bool,
        providers: Vec<String>,
    ) -> Self {
        Self {
            name: def.name.clone(),
            url: def.url.clone(),
            command: def.command.clone(),
            args: def.args.clone().unwrap_or_default(),
            changed,
            oauth_dropped,
            secret_removed,
            client_removed,
            providers,
            next: oauth_dropped.then(|| format!("ivar mcp auth {}", def.name)),
        }
    }
}

impl WriteHuman for McpEdited {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        let target = describe_target(self.url.as_deref(), self.command.as_deref(), &self.args);
        if self.changed {
            writeln!(
                w,
                "Updated MCP server `{}` ({target}) for: {}.",
                self.name,
                super::describe_providers(&self.providers)
            )?;
        } else {
            writeln!(
                w,
                "MCP server `{}` already has this definition ({target}).",
                self.name
            )?;
        }
        if let Some(var) = &self.secret_removed {
            writeln!(w, "Deleted its client secret `{var}`.")?;
        }
        if self.client_removed {
            writeln!(w, "Deleted this machine's OAuth client.")?;
        }
        if let Some(next) = &self.next {
            writeln!(w, "Next: {next}")?;
        }
        Ok(())
    }
}

/// Replace a declared MCP server's definition and materialise harness configs.
pub fn edit(ctx: &Ctx, input: &EditInput) -> Outcome<McpEdited> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;
    let existing = super::resolve_server(&manifest, &input.name)?;
    let mut new_def = super::server_def(
        &input.name,
        input.url.as_deref(),
        input.command.as_deref(),
        &input.args,
    )?;
    new_def.env.clone_from(&existing.env);
    if super::same_definition(existing, &new_def) {
        // As in `add`: a config an earlier run could not write is tried again.
        let (providers, warnings) = super::materialise_all(&layout, &manifest);
        return Ok(Report::with_warnings(
            McpEdited::from_def(existing, false, false, None, false, providers),
            warnings,
        ));
    }
    let same_origin = existing.type_ == new_def.type_ && existing.url == new_def.url;
    let oauth_dropped = existing.declares_login() && !same_origin;
    if same_origin {
        new_def.oauth.clone_from(&existing.oauth);
        new_def.auth = existing.auth;
    }
    let servers: Vec<McpServerDef> = manifest
        .mcp_servers()
        .iter()
        .map(|s| {
            if s.name == input.name {
                new_def.clone()
            } else {
                s.clone()
            }
        })
        .collect();
    let secrets = McpSecrets::read(&layout)?;
    let orphan = if oauth_dropped {
        super::orphan_secret(existing, &servers, &secrets)
    } else {
        None
    };
    let updated = manifest.with_mcp_servers(servers)?;
    // Before the manifest write: a failed deletion leaves the edit undone, so
    // running it again deletes the token.
    mcp_health::forget_server(&layout, &input.name)?;
    let client_removed = if same_origin {
        false
    } else {
        mcp_tokens::remove(&layout, &input.name)?;
        mcp_clients::remove(&layout, &input.name)?
    };
    Manifest::write(&layout, &updated)?;
    let (providers, warnings) = super::materialise_all(&layout, &updated);
    let secret_removed = match orphan {
        Some(var) => (secrets.remove_and_write(&layout, &var)? == Change::Updated).then_some(var),
        None => None,
    };
    let edited = McpEdited::from_def(
        &new_def,
        true,
        oauth_dropped,
        secret_removed,
        client_removed,
        providers,
    );
    Ok(Report::with_warnings(edited, warnings))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/mcp/edit.rs"]
mod tests;
