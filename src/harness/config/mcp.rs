//! MCP config materialisation: the hall's MCP server definitions written to
//! the per-provider config file at the hall root, one JSON key at a time.
//!
//! The "file belongs to the user" rule from the parent module applies here
//! with a JSON key standing in for the marker pair: `.mcp.json` is owned
//! wholesale, while `opencode.json`'s `mcp` key is merged and every other key
//! the user wrote survives. The Claude/OpenCode spelling translation lives
//! here.
//!
//! # Proxied servers
//!
//! A server ivar holds the tokens of (`McpServerDef::is_proxied`: a `url` with
//! an `oauth` block) is written, for every provider, as the stdio entry of
//! `McpServerDef::proxy_entry` under its usual `<hall>-<name>`; its URL and
//! client stay out of the provider's file.
//! The `oauth` objects written here are Slack's partner client, which
//! `providers::claude_code::mcp` adds to a Slack server with no `oauth` block
//! of its own, from the URL alone, and the one `providers::opencode::mcp`
//! writes for a `local` server that carries an `oauth` block by hand.

use camino::Utf8Path;

use crate::domain::mcp::McpServerDef;
use crate::domain::name::HallName;
use crate::domain::provider::Provider;
use crate::infra::json;

use crate::providers;

use super::doc;
use super::{Change, Error};

/// Materialise `provider`'s MCP config at `path` from `servers`.
///
/// This is the JSON half of the instruction-file block: idempotent by
/// comparison (nothing is written when the bytes already match), and respectful
/// of the user's own bytes — for a provider whose config file carries more than
/// MCP (OpenCode's `opencode.json`), only the provider's `mcp` key is replaced.
/// A file that exists but cannot be parsed as a JSON object is refused, never
/// clobbered.
///
/// # Errors
///
/// Returns [`Error`] if a server's transport is invalid, the existing config
/// cannot be parsed as a JSON object, or the merged document cannot be
/// written.
pub fn materialise_mcp(
    path: &Utf8Path,
    provider: Provider,
    servers: &[McpServerDef],
    hall: &HallName,
) -> Result<Change, Error> {
    if provider == Provider::Codex {
        return super::codex::materialise_mcp(path, servers, hall);
    }
    let servers_value = servers_doc(provider, servers, hall)?;
    let (existing, raw) = doc::read_doc(path)?;

    let Some(mut doc) = existing else {
        return doc::write_doc(path, &mcp_doc(provider, servers_value)).map(|_| Change::Created);
    };

    let object = doc.as_object_mut().ok_or_else(|| Error::McpNotObject {
        path: path.to_path_buf(),
    })?;
    object.insert(providers::mcp_root_key(provider).to_owned(), servers_value);
    // OpenCode's config carries a `$schema`; make sure one is there, without
    // clobbering one the user already wrote.
    if provider == Provider::OpenCode && !object.contains_key("$schema") {
        object.insert(
            "$schema".to_owned(),
            serde_json::json!("https://opencode.ai/config.json"),
        );
    }

    let rendered = json::to_canonical_string(&doc).map_err(|source| Error::Mcp {
        path: path.to_path_buf(),
        source,
    })?;
    if raw.as_deref() == Some(rendered.as_str()) {
        return Ok(Change::Unchanged);
    }

    doc::write_doc(path, &doc)?;
    Ok(Change::Updated)
}

/// Take the MCP key out of the config at `path` — the JSON half of the
/// instruction-file strip. Codex's `.codex/config.toml` carries the user's
/// whole project config, so only this hall's `mcp_servers` tables go, as
/// [`remove_hall_servers`] does.
///
/// The file is deleted only when the MCP key was its entire content (`.mcp.json`
/// with nothing but `mcpServers`); a file carrying other keys keeps them, minus
/// the MCP key. Absent file, or a file with no MCP key, is
/// [`Change::Unchanged`]. A file that cannot be parsed as a JSON object is
/// left alone — stripping a key out of something that is not an object has no
/// defined meaning, and deleting it would be the silent-overwrite bug again.
///
/// # Errors
///
/// Returns [`Error`] if the existing config cannot be parsed as a JSON
/// object or the merged document cannot be written.
pub fn remove_mcp(path: &Utf8Path, provider: Provider, hall: &HallName) -> Result<Change, Error> {
    if provider == Provider::Codex {
        return super::codex::remove_hall_servers(path, hall);
    }
    let (existing, _) = doc::read_doc(path)?;
    let Some(mut doc) = existing else {
        return Ok(Change::Unchanged);
    };

    let Some(object) = doc.as_object_mut() else {
        return Ok(Change::Unchanged);
    };
    if object.remove(providers::mcp_root_key(provider)).is_none() {
        return Ok(Change::Unchanged);
    }
    let is_empty = object.is_empty();

    doc::finish_removal(path, is_empty, &doc)
}

/// Take this hall's servers — the `mcpServers` entries named `<hall>-…` —
/// out of the config at `path`, leaving every server the user wrote.
///
/// An emptied `mcpServers` key is dropped, and the file is deleted when
/// nothing else is left. Absent file, non-object file, or no matching
/// server is [`Change::Unchanged`], as in [`remove_mcp`].
///
/// # Errors
///
/// Returns [`Error`] if the existing config cannot be parsed as JSON or the
/// remaining document cannot be written.
pub fn remove_hall_servers(
    path: &Utf8Path,
    provider: Provider,
    hall: &HallName,
) -> Result<Change, Error> {
    if provider == Provider::Codex {
        return super::codex::remove_hall_servers(path, hall);
    }
    let (existing, _) = doc::read_doc(path)?;
    let Some(mut doc) = existing else {
        return Ok(Change::Unchanged);
    };
    let Some(object) = doc.as_object_mut() else {
        return Ok(Change::Unchanged);
    };
    let root_key = providers::mcp_root_key(provider);
    let Some(servers) = object.get_mut(root_key).and_then(|v| v.as_object_mut()) else {
        return Ok(Change::Unchanged);
    };

    let prefix = format!("{hall}-");
    let before = servers.len();
    servers.retain(|name, _| !name.starts_with(&prefix));
    if servers.len() == before {
        return Ok(Change::Unchanged);
    }
    if servers.is_empty() {
        object.remove(root_key);
    }
    let is_empty = object.is_empty();

    doc::finish_removal(path, is_empty, &doc)
}

/// The full document `ivar` wants for `provider`: its `mcp` key holding
/// `servers`, plus OpenCode's `$schema`. Used only when the file is absent —
/// an existing file is merged key-by-key instead ([`materialise_mcp`]).
fn mcp_doc(provider: Provider, servers: serde_json::Value) -> serde_json::Value {
    let mut root = serde_json::Map::new();
    if provider == Provider::OpenCode {
        root.insert(
            "$schema".to_owned(),
            serde_json::json!("https://opencode.ai/config.json"),
        );
    }
    root.insert(providers::mcp_root_key(provider).to_owned(), servers);
    serde_json::Value::Object(root)
}

/// The `mcp` value itself: one entry per server, keyed by its hall-qualified
/// name — the provider boundary, where two halls' servers must stay distinct.
fn servers_doc(
    provider: Provider,
    servers: &[McpServerDef],
    hall: &HallName,
) -> Result<serde_json::Value, Error> {
    let mut map = serde_json::Map::new();
    for server in servers {
        let proxy = server.is_proxied().then(|| server.proxy_entry());
        let server = proxy.as_ref().unwrap_or(server);
        let transport = server
            .transport()
            .map_err(|transport| Error::InvalidMcpTransport {
                name: server.name.clone(),
                transport,
            })?;
        let name = server.materialised_name(hall);
        map.insert(
            name.clone(),
            providers::mcp_server_doc(provider, &name, server, transport),
        );
    }
    Ok(serde_json::Value::Object(map))
}
