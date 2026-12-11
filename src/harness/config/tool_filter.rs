//! Claude Code's `disallowedTools` in a session's `.claude/settings.local.json`.
//!
//! ivar owns the entries of `disallowedTools` that name this hall's servers
//! (`mcp__<hall>-…`). Every other entry, and every other key, is the user's
//! and survives byte for byte. A filter is visibility, not permission: the
//! guard still decides what may run.

use camino::Utf8Path;

use crate::domain::context::tool_filter::claude_owned_prefix;
use crate::domain::name::HallName;
use crate::infra::json;

use super::doc;
use super::{Change, Error};

const KEY: &str = "disallowedTools";

/// Make this hall's entries in `disallowedTools` at `path` exactly `rules`.
/// An emptied array is dropped, and the file with it when nothing else is in
/// it. A file that is not a JSON object, or a `disallowedTools` that is not an
/// array, is refused, never replaced.
///
/// # Errors
///
/// Returns [`Error`] if the file cannot be parsed as a JSON object or written.
pub fn materialise_claude_tool_filters(
    path: &Utf8Path,
    hall: &HallName,
    rules: &[String],
) -> Result<Change, Error> {
    let (existing, raw) = doc::read_doc(path)?;
    let created = existing.is_none();
    if created && rules.is_empty() {
        return Ok(Change::Unchanged);
    }
    let mut document =
        existing.unwrap_or_else(|| serde_json::Value::Object(serde_json::Map::new()));
    let not_object = || Error::McpNotObject {
        path: path.to_path_buf(),
    };
    let object = document.as_object_mut().ok_or_else(not_object)?;

    let prefix = claude_owned_prefix(hall);
    let mut entries: Vec<serde_json::Value> = match object.get(KEY) {
        None => Vec::new(),
        Some(serde_json::Value::Array(items)) => items.clone(),
        Some(_) => return Err(not_object()),
    };
    entries.retain(|entry| !entry.as_str().is_some_and(|rule| rule.starts_with(&prefix)));
    entries.extend(rules.iter().cloned().map(serde_json::Value::String));
    if entries.is_empty() {
        object.remove(KEY);
    } else {
        object.insert(KEY.to_owned(), serde_json::Value::Array(entries));
    }

    if object.is_empty() {
        if raw.is_none() {
            return Ok(Change::Unchanged);
        }
        return doc::finish_removal(path, true, &document);
    }
    let rendered = json::to_canonical_string(&document).map_err(|source| Error::Mcp {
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

#[cfg(test)]
#[path = "../../../tests/unit/harness/config/tool_filter.rs"]
mod tests;
