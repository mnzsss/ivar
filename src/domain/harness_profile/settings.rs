//! The two structured values the profile owns in native settings documents:
//! the `model` key and one SessionStart handler.

use serde_json::{Map, Value};
use toml_edit::DocumentMut;

use super::validation::literal_words;

mod json_edit;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Format {
    Json,
    Toml,
}

const UNREADABLE: &str = "the native document is not valid";
const SHAPE: &str = "the native document has an incompatible structure";

fn json(document: Option<&[u8]>) -> Result<Map<String, Value>, &'static str> {
    document.map_or_else(
        || Ok(Map::new()),
        |bytes| serde_json::from_slice(bytes).map_err(|_| UNREADABLE),
    )
}

fn toml(document: Option<&[u8]>) -> Result<DocumentMut, &'static str> {
    std::str::from_utf8(document.unwrap_or_default())
        .map_err(|_| UNREADABLE)?
        .parse()
        .map_err(|_| UNREADABLE)
}

/// The bytes of `document` once it holds `wanted`, rewriting only what differs.
fn render(document: Option<&[u8]>, wanted: Map<String, Value>) -> Result<Vec<u8>, &'static str> {
    let wanted = Value::Object(wanted);
    if let Some(bytes) = document {
        let text = std::str::from_utf8(bytes).map_err(|_| UNREADABLE)?;
        return json_edit::rewrite(text, &wanted)
            .map(String::into_bytes)
            .ok_or(SHAPE);
    }
    let mut bytes = serde_json::to_vec_pretty(&wanted).map_err(|_| SHAPE)?;
    bytes.push(b'\n');
    Ok(bytes)
}

pub(crate) fn model(
    format: Format,
    document: Option<&[u8]>,
) -> Result<Option<String>, &'static str> {
    match format {
        Format::Json => json(document)?
            .get("model")
            .map(|value| value.as_str().map(str::to_owned).ok_or(SHAPE))
            .transpose(),
        Format::Toml => toml(document)?
            .get("model")
            .map(|item| item.as_str().map(str::to_owned).ok_or(SHAPE))
            .transpose(),
    }
}

pub(crate) fn set_model(
    format: Format,
    document: Option<&[u8]>,
    model: Option<&str>,
) -> Result<Vec<u8>, &'static str> {
    match format {
        Format::Json => {
            let mut object = json(document)?;
            match model {
                Some(model) => object.insert("model".to_owned(), Value::from(model)),
                None => object.remove("model"),
            };
            render(document, object)
        }
        Format::Toml => {
            let mut table = toml(document)?;
            match model {
                Some(model) => {
                    let mut value = toml_edit::Value::from(model);
                    // Assigning in place keeps the comments around the key.
                    match table.get_mut("model") {
                        Some(item) => {
                            if let Some(previous) = item.as_value() {
                                *value.decor_mut() = previous.decor().clone();
                            }
                            *item = toml_edit::Item::Value(value);
                        }
                        None => {
                            table.insert("model", toml_edit::Item::Value(value));
                        }
                    }
                }
                None => {
                    table.remove("model");
                }
            }
            Ok(table.to_string().into_bytes())
        }
    }
}

/// The literal shapes that identify the handler the profile manages: a command
/// or script path with any revision between `prefix` and `suffix`.
#[derive(Debug)]
pub(crate) struct Slot {
    pub command: (String, String),
    pub script: (String, String),
}

fn matches_revision(text: &str, (prefix, suffix): &(String, String)) -> bool {
    text.strip_prefix(prefix.as_str())
        .and_then(|rest| rest.strip_suffix(suffix.as_str()))
        .is_some_and(|oid| {
            matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit())
        })
}

impl Slot {
    fn manages(&self, handler: &Value) -> bool {
        handler
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(|command| matches_revision(command, &self.command))
    }

    /// Whether another command names the snapshot script literally.
    fn collides(&self, command: &str) -> bool {
        matches_revision(command, &self.script)
            || literal_words(command)
                .iter()
                .any(|word| matches_revision(word, &self.script))
    }
}

/// The SessionStart groups, after checking their shape.
fn groups(document: &Map<String, Value>) -> Result<&[Value], &'static str> {
    let Some(hooks) = document.get("hooks") else {
        return Ok(&[]);
    };
    let Some(groups) = hooks.as_object().ok_or(SHAPE)?.get("SessionStart") else {
        return Ok(&[]);
    };
    let groups = groups.as_array().ok_or(SHAPE)?;
    for group in groups {
        let handlers = group.get("hooks").and_then(Value::as_array).ok_or(SHAPE)?;
        if !handlers.iter().all(Value::is_object) {
            return Err(SHAPE);
        }
    }
    Ok(groups)
}

fn handlers(group: &Value) -> impl Iterator<Item = &Value> {
    group
        .get("hooks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// The managed handler as its logical value: its group, holding only it.
pub(crate) fn hook(document: Option<&[u8]>, slot: &Slot) -> Result<Option<Vec<u8>>, &'static str> {
    let document = json(document)?;
    let mut found = None;
    for group in groups(&document)? {
        for handler in handlers(group) {
            if slot.manages(handler) {
                if found.is_some() {
                    return Err("duplicate managed SessionStart handlers");
                }
                let mut projected = group.as_object().ok_or(SHAPE)?.clone();
                projected.insert("hooks".to_owned(), Value::Array(vec![handler.clone()]));
                found = Some(serde_json::to_vec(&projected).map_err(|_| SHAPE)?);
            } else if handler
                .get("command")
                .and_then(Value::as_str)
                .is_some_and(|command| slot.collides(command))
            {
                return Err("another SessionStart handler already runs the profile script");
            }
        }
    }
    Ok(found)
}

/// Codex also reads handlers written inline in `config.toml`.
pub(crate) fn inline_hook_collides(
    document: Option<&[u8]>,
    slot: &Slot,
) -> Result<(), &'static str> {
    fn strings<'a>(item: &'a toml_edit::Value, found: &mut Vec<&'a str>) {
        match item {
            toml_edit::Value::String(text) => found.push(text.value()),
            toml_edit::Value::Array(array) => array.iter().for_each(|v| strings(v, found)),
            toml_edit::Value::InlineTable(table) => {
                table.iter().for_each(|(_, v)| strings(v, found));
            }
            _ => (),
        }
    }
    let table = toml(document)?;
    let Some(start) = table
        .get("hooks")
        .and_then(|hooks| hooks.get("SessionStart"))
    else {
        return Ok(());
    };
    let value = start.clone().into_value().map_err(|_| SHAPE)?;
    let mut found = Vec::new();
    strings(&value, &mut found);
    if found
        .iter()
        .any(|command| matches_revision(command, &slot.command) || slot.collides(command))
    {
        return Err("an inline SessionStart handler already runs the profile script");
    }
    Ok(())
}

/// Replace, append or remove the managed handler, leaving every other one.
pub(crate) fn set_hook(
    document: Option<&[u8]>,
    slot: &Slot,
    wanted: Option<&[u8]>,
) -> Result<Vec<u8>, &'static str> {
    let mut object = json(document)?;
    groups(&object)?;
    let wanted: Option<Value> = wanted
        .map(|bytes| serde_json::from_slice(bytes).map_err(|_| SHAPE))
        .transpose()?;
    let hooks = object
        .entry("hooks")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or(SHAPE)?;
    let groups = hooks
        .entry("SessionStart")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or(SHAPE)?;
    let position = groups
        .iter()
        .position(|group| handlers(group).any(|handler| slot.manages(handler)));
    let mut wanted = wanted;
    if let Some(index) = position
        && let Some(group) = groups.get_mut(index)
    {
        if handlers(group).count() == 1 {
            match wanted.take() {
                Some(wanted) => *group = wanted,
                None => {
                    groups.remove(index);
                }
            }
        } else if let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) {
            list.retain(|handler| !slot.manages(handler));
        }
    }
    groups.extend(wanted);
    if groups.is_empty() {
        hooks.remove("SessionStart");
    }
    if hooks.is_empty() {
        object.remove("hooks");
    }
    render(document, object)
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/harness_profile/settings.rs"]
mod tests;
