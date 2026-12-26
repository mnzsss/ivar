//! The MCP tool filters in a session's `.claude/settings.local.json`, as
//! `permissions.deny` rules: Claude Code neither shows nor runs a denied tool.
//!
//! ivar owns only the rules listed in its record,
//! [`Provider::CLAUDE_TOOL_FILTER_RECORD`](crate::domain::provider::Provider::CLAUDE_TOOL_FILTER_RECORD).
//! Every other rule and key is the user's. Earlier versions wrote the
//! filters to `disallowedTools`, which Claude Code ignores in a settings file;
//! this hall's entries there are removed.

use camino::Utf8Path;
use serde_json::{Map, Value};

use crate::domain::context::tool_filter::claude_owned_prefix;
use crate::domain::name::HallName;
use crate::infra::fs;
use crate::infra::json;

use super::doc;
use super::{Change, Error};

const LEGACY_KEY: &str = "disallowedTools";

/// Make ivar's rules in `permissions.deny` at `path` exactly `rules`, and
/// list in `record` which ones it added. A rule the user already had is not recorded,
/// so it is never removed. Without a readable record, nothing in
/// `permissions.deny` is removed.
///
/// An emptied key is dropped, and the file with it when nothing else is in it.
/// A file that is not a JSON object, a `permissions` that is not an object, or
/// a `deny` or `disallowedTools` that is not an array is refused, never
/// replaced. A call that changes nothing leaves the file's bytes alone.
///
/// The record is written first with the old and the new rules together, and
/// narrowed once the settings are written, so no rule ivar adds is ever left
/// without an owner. If the settings cannot be written, the old record is put
/// back. A crash in between, or a failed narrowing, leaves the record naming a
/// rule the settings do not hold.
///
/// # Errors
///
/// Returns [`Error`] if the settings cannot be parsed as a JSON object, or the
/// settings or the record cannot be written.
pub fn materialise_claude_tool_filters(
    path: &Utf8Path,
    record: &Utf8Path,
    hall: &HallName,
    rules: &[String],
) -> Result<Change, Error> {
    // Unreadable or unparsable means ivar owns nothing: keeping a stale rule
    // is safer than removing one of the user's.
    let owned: Vec<String> = json::read(record).ok().flatten().unwrap_or_default();

    let (existing, raw) = doc::read_doc(path)?;
    let original = existing.unwrap_or_else(|| Value::Object(Map::new()));
    let mut document = original.clone();
    let not_object = || Error::McpNotObject {
        path: path.to_path_buf(),
    };
    let object = document.as_object_mut().ok_or_else(not_object)?;

    drop_legacy_entries(path, object, &claude_owned_prefix(hall))?;
    let ours = replace_deny_rules(path, object, &owned, rules)?;

    // Owned before the settings name them: every old rule and every added one.
    let mut claimed = owned.clone();
    claimed.extend(ours.iter().filter(|rule| !owned.contains(rule)).cloned());
    if claimed != owned {
        write_record(record, &claimed)?;
    }
    let change = write_settings(path, &original, &document, raw.is_some()).inspect_err(|_| {
        if claimed != owned {
            // Best effort: the settings error is the one to report.
            write_record(record, &owned).ok();
        }
    })?;
    if ours != claimed {
        write_record(record, &ours)?;
    }
    Ok(change)
}

/// Write `document` over `original`; an emptied file that existed is removed.
fn write_settings(
    path: &Utf8Path,
    original: &Value,
    document: &Value,
    existed: bool,
) -> Result<Change, Error> {
    if document == original {
        return Ok(Change::Unchanged);
    }
    if existed && document.as_object().is_some_and(Map::is_empty) {
        return doc::finish_removal(path, true, document);
    }
    doc::write_doc(path, document)?;
    // A missing file reads as `{}`, so only `existed` tells the two apart.
    Ok(if existed {
        Change::Updated
    } else {
        Change::Created
    })
}

/// Remove this hall's entries from `disallowedTools`, and the key once empty.
fn drop_legacy_entries(
    path: &Utf8Path,
    object: &mut Map<String, Value>,
    prefix: &str,
) -> Result<(), Error> {
    let Some(value) = object.get_mut(LEGACY_KEY) else {
        return Ok(());
    };
    let entries = value.as_array_mut().ok_or_else(|| Error::SettingsShape {
        path: path.to_path_buf(),
        key: LEGACY_KEY,
        expected: "an array",
    })?;
    let before = entries.len();
    entries.retain(|entry| !entry.as_str().is_some_and(|rule| rule.starts_with(prefix)));
    if entries.len() != before && entries.is_empty() {
        object.remove(LEGACY_KEY);
    }
    Ok(())
}

/// Take the `owned` rules no longer wanted out of `permissions.deny` and add
/// the `rules` not already there. Returns the rules ivar now owns: the ones it
/// added, now or before.
fn replace_deny_rules(
    path: &Utf8Path,
    object: &mut Map<String, Value>,
    owned: &[String],
    rules: &[String],
) -> Result<Vec<String>, Error> {
    let shape = |key, expected| Error::SettingsShape {
        path: path.to_path_buf(),
        key,
        expected,
    };
    let mut permissions = match object.get("permissions") {
        None => Map::new(),
        Some(Value::Object(map)) => map.clone(),
        Some(_) => return Err(shape("permissions", "an object")),
    };
    let mut deny = match permissions.get("deny") {
        None => Vec::new(),
        Some(Value::Array(items)) => items.clone(),
        Some(_) => return Err(shape("permissions.deny", "an array")),
    };
    let before = deny.clone();
    let holds = |list: &[String], entry: &Value| {
        entry
            .as_str()
            .is_some_and(|rule| list.iter().any(|item| item == rule))
    };
    // A rule still wanted keeps its place, so an unchanged filter is a no-op.
    deny.retain(|entry| !holds(owned, entry) || holds(rules, entry));
    let mut ours = Vec::new();
    for rule in rules {
        if !deny.iter().any(|entry| entry.as_str() == Some(rule)) {
            deny.push(Value::String(rule.clone()));
            ours.push(rule.clone());
        } else if owned.contains(rule) {
            ours.push(rule.clone());
        }
    }
    // An empty `deny` or `permissions` the user wrote stays as it is.
    if deny != before {
        if deny.is_empty() {
            permissions.remove("deny");
        } else {
            permissions.insert("deny".to_owned(), Value::Array(deny));
        }
        if permissions.is_empty() {
            object.remove("permissions");
        } else {
            object.insert("permissions".to_owned(), Value::Object(permissions));
        }
    }
    Ok(ours)
}

/// Write the record of ivar's rules; an empty one is deleted.
fn write_record(record: &Utf8Path, rules: &[String]) -> Result<(), Error> {
    let failed = |source| Error::Mcp {
        path: record.to_path_buf(),
        source,
    };
    if !rules.is_empty() {
        return json::write_canonical(record, &rules).map_err(failed);
    }
    if record.exists() {
        fs::remove_file(record).map_err(|source| failed(json::Error::Fs(source)))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/unit/harness/config/tool_filter.rs"]
mod tests;
