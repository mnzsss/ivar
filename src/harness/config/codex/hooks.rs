//! Ivar's handlers in Codex's `.codex/hooks.json`, shaped
//! `{"hooks": {Event: [group]}}`. Ivar owns the handlers whose command is one
//! it wrote ([`is_ivar_command`]); a group left with no handlers goes, and a
//! user's own handlers survive, even inside a group that also held ivar's.

use camino::Utf8Path;

use super::codex_error;
use crate::harness::config::{Change, Error, doc};
use crate::providers;

/// The key the hooks hang off in `hooks.json`.
const HOOKS_KEY: &str = "hooks";

/// Whether `command` is a hook ivar wrote for Codex: exactly one of its
/// commands, or one followed by further arguments after a space.
pub(super) fn is_ivar_command(command: &str) -> bool {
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

/// Make ivar's hook handlers in `.codex/hooks.json` exactly
/// `providers::codex::hook::hooks_doc(capture)`, keeping every handler the
/// user wrote.
///
/// # Errors
///
/// Returns [`Error`] if the file is not a JSON object (or its `hooks` is not
/// one) or cannot be written.
pub(in crate::harness::config) fn materialise_hooks(
    path: &Utf8Path,
    capture: bool,
) -> Result<Change, Error> {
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
pub(in crate::harness::config) fn remove_hooks(path: &Utf8Path) -> Result<Change, Error> {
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
