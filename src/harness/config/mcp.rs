//! MCP config materialisation: the hall's MCP server definitions written to
//! the per-provider config file at the hall root, one JSON key at a time.
//!
//! The "file belongs to the user" rule from the parent module applies here one
//! server entry at a time: `ivar` replaces and removes only the entries it
//! wrote ([`is_ours`]), and every other server and key the user wrote survives.
//! The Claude/OpenCode spelling translation lives here.
//!
//! # Proxied servers
//!
//! Every server, HTTP or stdio, is written, for
//! every provider, as the stdio entry of `McpServerDef::proxy_entry` under its
//! usual `<hall>-<name>`; its URL, command and client stay out of the
//! provider's file. No `oauth` object is ever written: the proxy holds the
//! login.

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
/// of the user's own bytes — only the entries `ivar` wrote are replaced, so the
/// user's servers and other keys stay. A file that exists but cannot be parsed
/// as a JSON object, or that holds the user's server under a name the hall
/// needs, is refused, never clobbered.
///
/// # Errors
///
/// Returns [`Error`] if a server's transport is invalid, the existing config
/// cannot be parsed as a JSON object, its servers key is not an object, a
/// server `ivar` did not write has a hall server's name, or the merged document
/// cannot be written.
pub fn materialise_mcp(
    path: &Utf8Path,
    provider: Provider,
    servers: &[McpServerDef],
    hall: &HallName,
) -> Result<Change, Error> {
    if provider == Provider::Codex {
        return super::codex::materialise_mcp(path, servers, hall);
    }
    let wanted = servers_doc(provider, servers, hall)?;
    let (existing, raw) = doc::read_doc(path)?;

    let Some(mut doc) = existing else {
        return doc::write_doc(path, &mcp_doc(provider, wanted)).map(|_| Change::Created);
    };

    let object = doc.as_object_mut().ok_or_else(|| Error::McpNotObject {
        path: path.to_path_buf(),
    })?;
    let root_key = providers::mcp_root_key(provider);
    let entries = object
        .entry(root_key)
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .ok_or_else(|| Error::McpKeyNotObject {
            path: path.to_path_buf(),
            key: root_key,
        })?;
    entries.retain(|name, entry| !is_ours(name, entry, servers, hall));
    if let Some(name) = wanted.keys().find(|name| entries.contains_key(*name)) {
        return Err(Error::McpServerConflict {
            path: path.to_path_buf(),
            name: name.clone(),
        });
    }
    entries.extend(wanted);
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

/// Take `ivar`'s entries out of the config at `path` — the JSON half of the
/// instruction-file strip. Codex's `.codex/config.toml` carries the user's
/// whole project config, so only this hall's `mcp_servers` tables go, as
/// [`remove_hall_servers`] does.
///
/// Every server the user wrote stays. An emptied MCP key is dropped, and the
/// file is deleted when nothing else is left. Absent file, a file with no MCP
/// key, or one holding only the user's servers is [`Change::Unchanged`]. A file
/// that is not a JSON object is left alone — stripping a key out of something
/// that is not an object has no defined meaning, and deleting it would be the
/// silent-overwrite bug again.
///
/// # Errors
///
/// Returns [`Error`] if the existing config cannot be parsed as JSON, its
/// servers key is not an object, or the remaining document cannot be written.
pub fn remove_mcp(
    path: &Utf8Path,
    provider: Provider,
    servers: &[McpServerDef],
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
    let Some(value) = object.get_mut(root_key) else {
        return Ok(Change::Unchanged);
    };
    let entries = value
        .as_object_mut()
        .ok_or_else(|| Error::McpKeyNotObject {
            path: path.to_path_buf(),
            key: root_key,
        })?;

    let before = entries.len();
    entries.retain(|name, entry| !is_ours(name, entry, servers, hall));
    if entries.is_empty() {
        object.remove(root_key);
    } else if entries.len() == before {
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

/// Whether `ivar` wrote the entry `name`. JSON has no comment to mark it with,
/// so the name must start with `<hall>-` and either the entry runs `ivar`, or
/// it still spells the URL or command of the declared server of that name —
/// what versions from before the proxy wrote.
fn is_ours(
    name: &str,
    entry: &serde_json::Value,
    declared: &[McpServerDef],
    hall: &HallName,
) -> bool {
    if !name.starts_with(&format!("{hall}-")) {
        return false;
    }
    // OpenCode spells `command` as one array, the program first.
    let program = match entry.get("command") {
        Some(serde_json::Value::Array(parts)) => parts.first(),
        command => command,
    }
    .and_then(serde_json::Value::as_str);
    if program.and_then(|p| Utf8Path::new(p).file_stem()) == Some("ivar") {
        return true;
    }
    let url = entry.get("url").and_then(serde_json::Value::as_str);
    declared
        .iter()
        .filter(|server| server.materialised_name(hall) == name)
        .any(|server| {
            url.is_some() && url == server.url.as_deref()
                || program.is_some() && program == server.command.as_deref()
        })
}

/// The full document `ivar` wants for `provider`: its `mcp` key holding
/// `servers`, plus OpenCode's `$schema`. Used only when the file is absent —
/// an existing file is merged key-by-key instead ([`materialise_mcp`]).
fn mcp_doc(
    provider: Provider,
    servers: serde_json::Map<String, serde_json::Value>,
) -> serde_json::Value {
    let mut root = serde_json::Map::new();
    if provider == Provider::OpenCode {
        root.insert(
            "$schema".to_owned(),
            serde_json::json!("https://opencode.ai/config.json"),
        );
    }
    root.insert(
        providers::mcp_root_key(provider).to_owned(),
        serde_json::Value::Object(servers),
    );
    serde_json::Value::Object(root)
}

/// The `mcp` value itself: one entry per server, keyed by its hall-qualified
/// name — the provider boundary, where two halls' servers must stay distinct.
fn servers_doc(
    provider: Provider,
    servers: &[McpServerDef],
    hall: &HallName,
) -> Result<serde_json::Map<String, serde_json::Value>, Error> {
    let mut map = serde_json::Map::new();
    for server in servers {
        server
            .transport()
            .map_err(|transport| Error::InvalidMcpTransport {
                name: server.name.clone(),
                transport,
            })?;
        // Every provider reaches every server through `ivar mcp proxy`.
        let server = &server.proxy_entry();
        map.insert(
            server.materialised_name(hall),
            providers::mcp_server_doc(provider, server),
        );
    }
    Ok(map)
}
