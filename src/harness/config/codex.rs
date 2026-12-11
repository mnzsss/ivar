//! Codex's project config at the hall root, written without taking the
//! user's bytes: MCP servers into `.codex/config.toml` and hooks into
//! `.codex/hooks.json`.
//!
//! Both files are shared with the user, so ivar owns entries, not files:
//!
//! - `config.toml` is TOML and carries Codex's whole project config (model,
//!   sandbox, …). It is edited with `toml_edit`, which keeps the user's keys,
//!   comments and layout. Ivar owns the `[mcp_servers.<hall>-<name>]` tables
//!   it marked with a `# managed by ivar (hall: <hall>)` comment line, and
//!   nothing else: a server the user wrote, even under a name that starts
//!   with `<hall>-`, or one another hall wrote, survives. A user server under
//!   the very name ivar would write is refused, never overwritten. Comments
//!   the user put just above an ivar table parse into that table's prefix;
//!   they are kept when the table is rewritten and moved to whatever follows
//!   when it goes. A `[mcp_servers]` header the user wrote is never hidden or
//!   dropped.
//! - `hooks.json` carries `{"hooks": {Event: [group]}}`. Ivar owns the hook
//!   handlers whose command is one it wrote ([`is_ivar_command`]); a group
//!   left with no handlers goes, and a user's own handlers survive, even
//!   inside a group that also held ivar's.
//!
//! Formats measured against codex-cli 0.172.0; see `providers::codex`.

use camino::Utf8Path;
use toml_edit::{DocumentMut, Item, Table, value};

use crate::domain::context::profile::Selection;
use crate::domain::context::tool_filter::ServerFilter;
use crate::domain::mcp::McpServerDef;
use crate::domain::name::HallName;
use crate::infra::fs;
use crate::providers;

use super::doc;
use super::{Change, Error};

/// The key the hooks hang off in `hooks.json`.
const HOOKS_KEY: &str = "hooks";

/// Whether `command` is a hook ivar wrote for Codex: exactly one of its
/// commands, or one followed by further arguments after a space.
fn is_ivar_command(command: &str) -> bool {
    [
        "ivar guard --provider codex",
        "ivar memory capture --provider codex",
        "ivar memory brief --provider codex",
    ]
    .iter()
    .any(|owned| {
        command
            .strip_prefix(owned)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
    })
}

/// The comment line that marks a server table as written by `hall`.
fn owner_marker(hall: &HallName) -> String {
    format!("# managed by ivar (hall: {hall})")
}

/// Whether the server `name` in `table` carries `hall`'s marker.
fn is_owned(table: &Table, name: &str, hall: &HallName) -> bool {
    let marker = owner_marker(hall);
    table
        .get(name)
        .and_then(Item::as_table)
        .and_then(|server| server.decor().prefix())
        .and_then(|prefix| prefix.as_str())
        .is_some_and(|prefix| prefix.lines().any(|line| line.trim() == marker))
}

/// A server table of this hall's, taken out of `mcp_servers`.
struct Taken {
    name: String,
    /// The user's lines in its prefix (comments written just above it), with
    /// the owner marker taken out; `None` when there were none.
    user_prefix: Option<String>,
    /// Where it sat in the document.
    position: Option<isize>,
}

/// The user's lines in `server`'s prefix: everything but `hall`'s marker,
/// when any of it is more than whitespace.
fn user_prefix(server: &Table, hall: &HallName) -> Option<String> {
    let marker = owner_marker(hall);
    let prefix = server.decor().prefix()?.as_str()?;
    let kept: Vec<&str> = prefix
        .lines()
        .filter(|line| line.trim() != marker)
        .collect();
    if kept.iter().all(|line| line.trim().is_empty()) {
        return None;
    }
    Some(format!("{}\n", kept.join("\n")))
}

/// Take every server of `hall` (by marker) out of `table`.
fn take_owned(table: &mut Table, hall: &HallName) -> Vec<Taken> {
    let owned: Vec<String> = table
        .iter()
        .map(|(name, _)| name.to_owned())
        .filter(|name| is_owned(table, name, hall))
        .collect();
    owned
        .into_iter()
        .map(|name| {
            let server = table.get(&name).and_then(Item::as_table);
            let taken = Taken {
                user_prefix: server.and_then(|server| user_prefix(server, hall)),
                position: server.and_then(Table::position),
                name,
            };
            table.remove(&taken.name);
            taken
        })
        .collect()
}

/// Put the user's comments of tables that went (`(position, text)`) in front
/// of the next table in the document, or at its end when none follows, so
/// they stay where they were.
fn rehome_comments(document: &mut DocumentMut, orphaned: Vec<(Option<isize>, String)>) {
    for (position, text) in orphaned {
        let next = position.and_then(|after| {
            let mut best = None;
            next_position(document.as_table(), after, &mut best);
            best
        });
        let next_table = next.and_then(|at| table_at(document.as_table_mut(), at));
        match next_table {
            Some(table) => {
                let rest = table
                    .decor()
                    .prefix()
                    .and_then(|prefix| prefix.as_str())
                    .unwrap_or_default()
                    .to_owned();
                table.decor_mut().set_prefix(format!("{text}{rest}"));
            }
            None => {
                let rest = document.trailing().as_str().unwrap_or_default().to_owned();
                document.set_trailing(format!("{text}{rest}"));
            }
        }
    }
}

/// Every printed table under `table`, recursively, with its document
/// position: implicit tables print no header, so nothing can sit before them.
fn printed_tables(table: &Table) -> Vec<&Table> {
    let mut found = Vec::new();
    for (_, item) in table {
        match item {
            Item::Table(child) => {
                if !child.is_implicit() {
                    found.push(child);
                }
                found.extend(printed_tables(child));
            }
            Item::ArrayOfTables(array) => {
                for child in array.iter() {
                    found.push(child);
                    found.extend(printed_tables(child));
                }
            }
            Item::None | Item::Value(_) => {}
        }
    }
    found
}

/// The smallest table position after `after`, into `best`.
fn next_position(table: &Table, after: isize, best: &mut Option<isize>) {
    for child in printed_tables(table) {
        if let Some(position) = child.position()
            && position > after
            && best.is_none_or(|best| position < best)
        {
            *best = Some(position);
        }
    }
}

/// The printed table at document position `at`.
fn table_at(table: &mut Table, at: isize) -> Option<&mut Table> {
    for (_, item) in table.iter_mut() {
        let found = match item {
            Item::Table(child) => {
                if !child.is_implicit() && child.position() == Some(at) {
                    return Some(child);
                }
                table_at(child, at)
            }
            Item::ArrayOfTables(array) => array.iter_mut().find_map(|child| {
                if child.position() == Some(at) {
                    Some(child)
                } else {
                    table_at(child, at)
                }
            }),
            Item::None | Item::Value(_) => None,
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

fn codex_error(path: &Utf8Path, message: impl Into<String>) -> Error {
    Error::CodexConfig {
        path: path.to_path_buf(),
        message: message.into(),
    }
}

fn artifact_error(path: &Utf8Path, source: fs::Error) -> Error {
    Error::Artifact {
        path: path.to_path_buf(),
        source,
    }
}

/// Parse the config at `path`: the document and its raw text, or an empty
/// document when the file is absent. Text that is not TOML is refused, never
/// replaced.
fn read_config(path: &Utf8Path) -> Result<(DocumentMut, Option<String>), Error> {
    let raw = fs::read_text(path).map_err(|source| artifact_error(path, source))?;
    let document = match &raw {
        Some(text) => text
            .parse::<DocumentMut>()
            .map_err(|error| codex_error(path, format!("it is not valid TOML: {error}")))?,
        None => DocumentMut::new(),
    };
    Ok((document, raw))
}

/// Write `document` when it differs from `raw`; `Unchanged` otherwise.
fn commit_config(
    path: &Utf8Path,
    document: &DocumentMut,
    raw: Option<&str>,
) -> Result<Change, Error> {
    let rendered = document.to_string();
    if raw == Some(rendered.as_str()) {
        return Ok(Change::Unchanged);
    }
    if let Some(parent) = path.parent() {
        fs::ensure_dir(parent).map_err(|source| artifact_error(path, source))?;
    }
    fs::write_text(path, &rendered).map_err(|source| artifact_error(path, source))?;
    Ok(if raw.is_some() {
        Change::Updated
    } else {
        Change::Created
    })
}

/// The `mcp_servers` table of `document`, created when absent. Refused when
/// the key holds something that is not a table.
fn servers_table<'a>(
    path: &Utf8Path,
    document: &'a mut DocumentMut,
) -> Result<&'a mut Table, Error> {
    let key = providers::mcp_root_key(crate::domain::provider::Provider::Codex);
    let created = !document.as_table().contains_key(key);
    let item = document
        .as_table_mut()
        .entry(key)
        .or_insert_with(|| Item::Table(Table::new()));
    let table = item
        .as_table_mut()
        .ok_or_else(|| codex_error(path, format!("`{key}` is not a table")))?;
    // A table ivar creates prints only its `[mcp_servers.<name>]` headers; a
    // `[mcp_servers]` header the user wrote stays.
    if created {
        table.set_implicit(true);
    }
    Ok(table)
}

/// Make this hall's `[mcp_servers.<hall>-<name>]` tables in the config at
/// `path` exactly `servers`, leaving every other key and server alone.
///
/// # Errors
///
/// Returns [`Error`] if a server's transport is invalid, the config is not
/// valid TOML, or the result cannot be written.
pub(super) fn materialise_mcp(
    path: &Utf8Path,
    servers: &[McpServerDef],
    hall: &HallName,
) -> Result<Change, Error> {
    let (mut document, raw) = read_config(path)?;
    let table = servers_table(path, &mut document)?;
    let taken = take_owned(table, hall);
    if let Some(name) = servers
        .iter()
        .map(|server| server.materialised_name(hall))
        .find(|name| table.contains_key(name))
    {
        return Err(Error::CodexServerConflict {
            path: path.to_path_buf(),
            name,
        });
    }

    let marker = owner_marker(hall);
    for server in servers {
        let transport = server
            .transport()
            .map_err(|transport| Error::InvalidMcpTransport {
                name: server.name.clone(),
                transport,
            })?;
        let name = server.materialised_name(hall);
        let doc = providers::mcp_server_doc(
            crate::domain::provider::Provider::Codex,
            &name,
            server,
            transport,
        );
        let mut item = json_item(&doc);
        let previous = taken.iter().find(|taken| taken.name == name);
        if let Some(server_table) = item.as_table_mut() {
            let user = previous
                .and_then(|taken| taken.user_prefix.as_deref())
                .unwrap_or("\n");
            server_table
                .decor_mut()
                .set_prefix(format!("{user}{marker}\n"));
            server_table.set_position(previous.and_then(|taken| taken.position));
        }
        table.insert(&name, item);
    }
    let emptied = table.is_empty() && table.is_implicit();
    let orphaned = taken
        .into_iter()
        .filter(|taken| {
            !servers
                .iter()
                .any(|server| server.materialised_name(hall) == taken.name)
        })
        .filter_map(|taken| taken.user_prefix.map(|text| (taken.position, text)))
        .collect();
    if emptied {
        drop_empty_servers(&mut document);
    }
    rehome_comments(&mut document, orphaned);
    commit_config(path, &document, raw.as_deref())
}

/// Take this hall's servers out of the config at `path`: an emptied
/// `mcp_servers` table goes, and the file is deleted when nothing else is
/// left in it. Absent file, or no such server, is [`Change::Unchanged`].
///
/// # Errors
///
/// Returns [`Error`] if the config is not valid TOML or cannot be written.
pub(super) fn remove_hall_servers(path: &Utf8Path, hall: &HallName) -> Result<Change, Error> {
    let (mut document, raw) = read_config(path)?;
    if raw.is_none() {
        return Ok(Change::Unchanged);
    }
    let key = providers::mcp_root_key(crate::domain::provider::Provider::Codex);
    let Some(table) = document
        .as_table_mut()
        .get_mut(key)
        .and_then(Item::as_table_mut)
    else {
        return Ok(Change::Unchanged);
    };
    let taken = take_owned(table, hall);
    if taken.is_empty() {
        return Ok(Change::Unchanged);
    }
    let emptied = table.is_empty() && table.is_implicit();
    if emptied {
        drop_empty_servers(&mut document);
    }
    rehome_comments(
        &mut document,
        taken
            .into_iter()
            .filter_map(|taken| taken.user_prefix.map(|text| (taken.position, text)))
            .collect(),
    );
    if document.as_table().is_empty() && document.to_string().trim().is_empty() {
        fs::remove_file(path).map_err(|source| artifact_error(path, source))?;
        return Ok(Change::Removed);
    }
    commit_config(path, &document, raw.as_deref()).map(|_| Change::Removed)
}

fn drop_empty_servers(document: &mut DocumentMut) {
    let key = providers::mcp_root_key(crate::domain::provider::Provider::Codex);
    document.as_table_mut().remove(key);
}

/// The per-server tool keys ivar owns inside a `[mcp_servers.<hall>-<name>]`
/// table: Codex's allow and deny lists for that server's tools.
const TOOL_KEYS: [&str; 2] = ["enabled_tools", "disabled_tools"];

/// Make the `enabled_tools` / `disabled_tools` keys of this hall's server
/// tables in the config at `path` exactly `filters`, leaving every other key,
/// table and comment alone. A table that held nothing else is dropped with
/// its filter, and the file with it when nothing is left.
///
/// Codex loads project config only from a trusted project; the caller decides
/// whether this one is, and reports the filter as not applied when it is not.
///
/// # Errors
///
/// Returns [`Error`] if the config is not valid TOML, `mcp_servers` is not a
/// table, or the result cannot be written.
pub(super) fn materialise_tool_filters(
    path: &Utf8Path,
    hall: &HallName,
    filters: &[ServerFilter],
) -> Result<Change, Error> {
    let (mut document, raw) = read_config(path)?;
    let prefix = format!("{hall}-");
    let key = providers::mcp_root_key(crate::domain::provider::Provider::Codex);
    if let Some(servers) = document
        .as_table_mut()
        .get_mut(key)
        .and_then(Item::as_table_mut)
    {
        let owned: Vec<String> = servers
            .iter()
            .map(|(name, _)| name.to_owned())
            .filter(|name| name.starts_with(&prefix))
            .collect();
        for name in owned {
            if let Some(table) = servers.get_mut(&name).and_then(Item::as_table_mut) {
                for tool_key in TOOL_KEYS {
                    table.remove(tool_key);
                }
            }
        }
    }
    for filter in filters {
        let servers = servers_table(path, &mut document)?;
        // Only a server ivar's MCP materialisation already defined: a bare
        // table with no `command` / `url` could make the config invalid.
        let Some(item) = servers.get_mut(&filter.server) else {
            continue;
        };
        let table = item.as_table_mut().ok_or_else(|| {
            codex_error(path, format!("`{key}.{}` is not a table", filter.server))
        })?;
        let (tool_key, names) = match &filter.selection {
            Selection::Allow(names) => (TOOL_KEYS[0], names),
            Selection::Deny(names) => (TOOL_KEYS[1], names),
        };
        let mut array = toml_edit::Array::new();
        for name in names {
            array.push(name.as_str());
        }
        table.insert(tool_key, value(array));
    }
    if let Some(servers) = document
        .as_table_mut()
        .get_mut(key)
        .and_then(Item::as_table_mut)
    {
        servers.retain(|name, item| {
            !(name.starts_with(&prefix) && item.as_table().is_some_and(Table::is_empty))
        });
    }
    if document
        .get(key)
        .and_then(Item::as_table)
        .is_some_and(Table::is_empty)
    {
        drop_empty_servers(&mut document);
    }
    if document.as_table().is_empty() && raw.is_some() {
        fs::remove_file(path).map_err(|source| artifact_error(path, source))?;
        return Ok(Change::Removed);
    }
    if document.as_table().is_empty() {
        return Ok(Change::Unchanged);
    }
    commit_config(path, &document, raw.as_deref())
}

/// A JSON value as a TOML item: objects become tables, strings, booleans and
/// numbers scalars, arrays inline arrays. `null` has no TOML form and is
/// dropped by the caller's object loop.
fn json_item(value_: &serde_json::Value) -> Item {
    match value_ {
        serde_json::Value::Object(map) => {
            let mut table = Table::new();
            for (key, child) in map {
                if !child.is_null() {
                    table.insert(key, json_item(child));
                }
            }
            Item::Table(table)
        }
        serde_json::Value::Array(items) => {
            let mut array = toml_edit::Array::new();
            for child in items {
                if let Item::Value(scalar) = json_item(child) {
                    array.push(scalar);
                }
            }
            value(array)
        }
        serde_json::Value::String(text) => value(text.as_str()),
        serde_json::Value::Bool(flag) => value(*flag),
        serde_json::Value::Number(number) => number
            .as_i64()
            .map_or_else(|| value(number.as_f64().unwrap_or_default()), value),
        serde_json::Value::Null => Item::None,
    }
}

/// Make ivar's hook handlers in `.codex/hooks.json` exactly
/// `providers::codex::hook::hooks_doc(capture)`, keeping every handler the
/// user wrote.
///
/// # Errors
///
/// Returns [`Error`] if the file is not a JSON object (or its `hooks` is not
/// one) or cannot be written.
pub(super) fn materialise_hooks(path: &Utf8Path, capture: bool) -> Result<Change, Error> {
    let (existing, raw) = doc::read_doc(path)?;
    let created = existing.is_none();
    let mut document =
        existing.unwrap_or_else(|| serde_json::Value::Object(serde_json::Map::new()));
    let object = document
        .as_object_mut()
        .ok_or_else(|| Error::McpNotObject {
            path: path.to_path_buf(),
        })?;
    let hooks = object
        .entry(HOOKS_KEY)
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
        .as_object_mut()
        .ok_or_else(|| codex_error(path, "`hooks` is not an object"))?;

    strip_ivar_handlers(hooks);
    if let serde_json::Value::Object(wanted) = providers::codex::hook::hooks_doc(capture) {
        for (event, groups) in wanted {
            let entry = hooks
                .entry(event)
                .or_insert_with(|| serde_json::Value::Array(Vec::new()));
            if let (Some(existing), serde_json::Value::Array(new)) = (entry.as_array_mut(), groups)
            {
                existing.extend(new);
            }
        }
    }

    let rendered =
        crate::infra::json::to_canonical_string(&document).map_err(|source| Error::Mcp {
            path: path.to_path_buf(),
            source,
        })?;
    if raw.as_deref() == Some(rendered.as_str()) {
        return Ok(Change::Unchanged);
    }
    doc::write_doc(path, &document)?;
    Ok(if created {
        Change::Created
    } else {
        Change::Updated
    })
}

/// Take ivar's hook handlers out of `.codex/hooks.json`; the file goes only
/// when nothing else was in it. Absent file, or no ivar handler, is
/// [`Change::Unchanged`].
///
/// # Errors
///
/// Returns [`Error`] if the file cannot be parsed as JSON or written.
pub(super) fn remove_hooks(path: &Utf8Path) -> Result<Change, Error> {
    let (existing, _) = doc::read_doc(path)?;
    let Some(mut document) = existing else {
        return Ok(Change::Unchanged);
    };
    let Some(object) = document.as_object_mut() else {
        return Ok(Change::Unchanged);
    };
    let Some(hooks) = object
        .get_mut(HOOKS_KEY)
        .and_then(serde_json::Value::as_object_mut)
    else {
        return Ok(Change::Unchanged);
    };
    if !strip_ivar_handlers(hooks) {
        return Ok(Change::Unchanged);
    }
    if hooks.is_empty() {
        object.remove(HOOKS_KEY);
    }
    let is_empty = object.is_empty();
    doc::finish_removal(path, is_empty, &document)
}

/// Remove every ivar-owned handler from `hooks`, then every group and event
/// that is left empty. Returns whether anything was removed.
fn strip_ivar_handlers(hooks: &mut serde_json::Map<String, serde_json::Value>) -> bool {
    let mut removed = false;
    for groups in hooks.values_mut() {
        let Some(groups) = groups.as_array_mut() else {
            continue;
        };
        let mut emptied = Vec::new();
        for (index, group) in groups.iter_mut().enumerate() {
            let Some(handlers) = group
                .get_mut("hooks")
                .and_then(serde_json::Value::as_array_mut)
            else {
                continue;
            };
            let before = handlers.len();
            handlers.retain(|handler| {
                !handler
                    .get("command")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(is_ivar_command)
            });
            if handlers.len() != before {
                removed = true;
                if handlers.is_empty() {
                    emptied.push(index);
                }
            }
        }
        for index in emptied.into_iter().rev() {
            groups.remove(index);
        }
    }
    hooks.retain(|_, groups| groups.as_array().is_none_or(|groups| !groups.is_empty()));
    removed
}

#[cfg(test)]
#[path = "../../../tests/unit/harness/config/codex.rs"]
mod tests;
