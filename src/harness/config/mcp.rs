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
/// whole project config, so only this hall's `mcp_servers` tables go.
///
/// Every server the user wrote stays. An MCP key this empties is dropped, and
/// the file is deleted when nothing else is left. Absent file, a file with no
/// MCP key, or one with none of `ivar`'s entries is [`Change::Unchanged`]: an
/// empty MCP key the user wrote stays, unless the whole file is byte for byte
/// what `ivar` writes for a hall with no servers. A file that is not a JSON
/// object is left alone — stripping a key out of something that is not an
/// object has no defined meaning, and deleting it would be the silent-overwrite
/// bug again.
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
    let (existing, raw) = doc::read_doc(path)?;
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
    if entries.len() == before && raw != Some(empty_doc(path, provider)?) {
        return Ok(Change::Unchanged);
    }
    if entries.is_empty() {
        object.remove(root_key);
    }
    let is_empty = object.is_empty();

    doc::finish_removal(path, is_empty, &doc)
}

/// The bytes `ivar` writes for a hall with no servers.
fn empty_doc(path: &Utf8Path, provider: Provider) -> Result<String, Error> {
    let doc = mcp_doc(provider, serde_json::Map::new());
    json::to_canonical_string(&doc).map_err(|source| Error::Mcp {
        path: path.to_path_buf(),
        source,
    })
}

/// Whether `ivar` wrote the entry `name`. JSON has no comment to mark it with,
/// so the name must start with `<hall>-` and either the entry runs `ivar`, or
/// it is what a version from before the proxy wrote for the declared server of
/// that name: the same URL or command, arguments and environment. No version
/// ever wrote `headers`, so an entry that has them is the user's.
fn is_ours(
    name: &str,
    entry: &serde_json::Value,
    declared: &[McpServerDef],
    hall: &HallName,
) -> bool {
    if !name.starts_with(&format!("{hall}-")) {
        return false;
    }
    let command = command_line(entry);
    let program = command.first().and_then(|program| program.as_str());
    if program.and_then(|p| Utf8Path::new(p).file_stem()) == Some("ivar") {
        return true;
    }
    declared
        .iter()
        .any(|server| server.materialised_name(hall) == name && spells(entry, server))
}

/// Whether `entry` is what a version from before the proxy wrote for `server`.
fn spells(entry: &serde_json::Value, server: &McpServerDef) -> bool {
    let command: Vec<_> = server
        .command
        .iter()
        .chain(server.args.iter().flatten())
        .collect();
    let env = entry.get("env").or_else(|| entry.get("environment"));
    entry.get("headers").is_none()
        && serde_json::json!(entry.get("url")) == serde_json::json!(server.url)
        && serde_json::json!(command_line(entry)) == serde_json::json!(command)
        && serde_json::json!(env) == serde_json::json!(server.env)
}

/// The program `entry` runs, then its arguments. OpenCode spells them as one
/// `command` array.
fn command_line(entry: &serde_json::Value) -> Vec<&serde_json::Value> {
    let mut parts: Vec<_> = match entry.get("command") {
        Some(serde_json::Value::Array(parts)) => parts.iter().collect(),
        program => program.into_iter().collect(),
    };
    if let Some(serde_json::Value::Array(args)) = entry.get("args") {
        parts.extend(args);
    }
    parts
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
