//! Rewrite a JSON document to a new value without disturbing what stays the
//! same: key order, spacing and the spelling of values are kept.

use std::collections::BTreeSet;
use std::fmt;

use serde::Serialize;
use serde::de::{Deserializer, MapAccess, Visitor};
use serde_json::value::RawValue;
use serde_json::{Map, Value};

/// How the document is laid out, for the text that has to be written anew.
struct Style<'a> {
    newline: &'a str,
    /// Empty for a document written on one line.
    indent: &'a str,
}

impl<'a> Style<'a> {
    fn of(document: &'a str) -> Self {
        let newline = if document.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let indent = document
            .trim()
            .lines()
            .skip(1)
            .map(|line| {
                let end = line.len() - line.trim_start_matches([' ', '\t']).len();
                line.get(..end).unwrap_or_default()
            })
            .find(|indent| !indent.is_empty())
            .unwrap_or(
                if document.trim().contains('\n') || document.trim() == "{}" {
                    "  "
                } else {
                    ""
                },
            );
        Self { newline, indent }
    }

    /// New text for `value`, on a line that starts with `margin`.
    fn write(&self, value: &Value, margin: &str) -> Option<String> {
        if self.indent.is_empty() {
            return serde_json::to_string(value).ok();
        }
        let mut bytes = Vec::new();
        let formatter = serde_json::ser::PrettyFormatter::with_indent(self.indent.as_bytes());
        value
            .serialize(&mut serde_json::Serializer::with_formatter(
                &mut bytes, formatter,
            ))
            .ok()?;
        let text = String::from_utf8(bytes).ok()?;
        Some(text.replace('\n', &format!("{}{margin}", self.newline)))
    }
}

/// The members of an object in the order written, duplicates included.
struct Members<'a>(Vec<(String, &'a RawValue)>);

impl<'de> Visitor<'de> for Members<'de> {
    type Value = Self;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an object")
    }

    fn visit_map<A: MapAccess<'de>>(mut self, mut map: A) -> Result<Self, A::Error> {
        while let Some(member) = map.next_entry()? {
            self.0.push(member);
        }
        Ok(self)
    }
}

fn members(text: &str) -> Option<Vec<(String, &RawValue)>> {
    let mut deserializer = serde_json::Deserializer::from_str(text);
    let members = deserializer.deserialize_map(Members(Vec::new())).ok()?;
    Some(members.0)
}

/// One entry of a container as written.
struct Entry<'a> {
    /// What separates it from the entry or bracket before it.
    lead: &'a str,
    /// An object member's key and colon; empty in an array.
    key: &'a str,
    value: &'a str,
}

/// Cut a container into its entries, given the text of each value in order.
/// Also returns what follows the last one, closing bracket included.
fn entries<'a>(
    text: &'a str,
    values: impl Iterator<Item = &'a str>,
) -> Option<(Vec<Entry<'a>>, &'a str)> {
    let mut entries = Vec::new();
    let mut end = 1;
    for value in values {
        let at = value.as_ptr().addr().checked_sub(text.as_ptr().addr())?;
        let between = text.get(end..at)?;
        let lead = between.len()
            - between
                .trim_start_matches([' ', '\t', '\r', '\n', ','])
                .len();
        entries.push(Entry {
            lead: between.get(..lead)?,
            key: between.get(lead..)?,
            value,
        });
        end = at + value.len();
    }
    Some((entries, text.get(end..)?))
}

/// The leading whitespace of the line `text` ends on.
fn margin_of<'a>(lead: &'a str, otherwise: &'a str) -> &'a str {
    lead.rsplit_once('\n')
        .map_or(otherwise, |(_, margin)| margin)
}

/// Join the pieces of a container. `added` are written the way the existing
/// entries are separated.
fn assemble(
    brackets: (char, char),
    kept: Vec<(&str, String)>,
    added: Vec<(Option<String>, &Value)>,
    original: &[Entry<'_>],
    tail: &str,
    style: &Style<'_>,
    margin: &str,
) -> Option<String> {
    let (open, close) = brackets;
    if kept.is_empty() && added.is_empty() {
        return Some(format!("{open}{close}"));
    }
    let child = format!("{margin}{}", style.indent);
    let broken = if style.indent.is_empty() {
        String::new()
    } else {
        format!("{}{child}", style.newline)
    };
    let first = original.first().map_or(broken.as_str(), |entry| entry.lead);
    let next = original
        .get(1)
        .map_or_else(|| format!(",{first}"), |entry| entry.lead.to_owned());
    let inner = margin_of(first, &child);
    let tail = if original.is_empty() {
        if style.indent.is_empty() {
            close.to_string()
        } else {
            format!("{}{margin}{close}", style.newline)
        }
    } else {
        tail.to_owned()
    };

    let mut out = String::from(open);
    let mut empty = true;
    for (lead, body) in kept {
        out.push_str(if empty { first } else { lead });
        out.push_str(&body);
        empty = false;
    }
    for (key, value) in added {
        out.push_str(if empty { first } else { &next });
        if let Some(key) = key {
            out.push_str(&serde_json::to_string(&key).ok()?);
            out.push_str(if style.indent.is_empty() { ":" } else { ": " });
        }
        out.push_str(&style.write(value, inner)?);
        empty = false;
    }
    out.push_str(&tail);
    Some(out)
}

fn object(
    text: &str,
    wanted: &Map<String, Value>,
    style: &Style<'_>,
    margin: &str,
) -> Option<String> {
    let members = members(text)?;
    let (original, tail) = entries(text, members.iter().map(|(_, value)| value.get()))?;
    let mut kept = Vec::new();
    for (index, ((name, _), entry)) in members.iter().zip(&original).enumerate() {
        let Some(value) = wanted.get(name) else {
            continue;
        };
        // Only the last of duplicate keys is in effect.
        let shadowed = members
            .iter()
            .skip(index + 1)
            .any(|(other, _)| other == name);
        let body = if shadowed {
            entry.value.to_owned()
        } else {
            patch(entry.value, value, style, margin_of(entry.lead, margin))?
        };
        kept.push((entry.lead, format!("{}{body}", entry.key)));
    }
    let present: BTreeSet<_> = members.iter().map(|(name, _)| name).collect();
    let added = wanted
        .iter()
        .filter(|(name, _)| !present.contains(name))
        .map(|(name, value)| (Some(name.clone()), value))
        .collect();
    assemble(('{', '}'), kept, added, &original, tail, style, margin)
}

fn array(text: &str, wanted: &[Value], style: &Style<'_>, margin: &str) -> Option<String> {
    let items: Vec<&RawValue> = serde_json::from_str(text).ok()?;
    let (original, tail) = entries(text, items.iter().map(|item| item.get()))?;
    let old: Vec<Value> = serde_json::from_str(text).ok()?;
    let prefix = old.iter().zip(wanted).take_while(|(a, b)| a == b).count();
    let suffix = old
        .iter()
        .skip(prefix)
        .rev()
        .zip(wanted.iter().skip(prefix).rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut kept = Vec::new();
    for (index, entry) in original.iter().enumerate() {
        // Where this item goes; `None` when it is one of those removed.
        let target = if index >= old.len() - suffix {
            Some(wanted.len() - (old.len() - index))
        } else {
            (index < wanted.len() - suffix).then_some(index)
        };
        if let Some(value) = target.and_then(|at| wanted.get(at)) {
            let body = patch(entry.value, value, style, margin_of(entry.lead, margin))?;
            kept.push((entry.lead, body));
        }
    }
    // Items are only ever added at the end.
    let added = wanted
        .iter()
        .skip(old.len())
        .map(|value| (None, value))
        .collect();
    assemble(('[', ']'), kept, added, &original, tail, style, margin)
}

fn patch(text: &str, wanted: &Value, style: &Style<'_>, margin: &str) -> Option<String> {
    let current: Value = serde_json::from_str(text).ok()?;
    if current == *wanted {
        return Some(text.to_owned());
    }
    match (current, wanted) {
        (Value::Object(_), Value::Object(wanted)) => object(text, wanted, style, margin),
        (Value::Array(_), Value::Array(wanted)) => array(text, wanted, style, margin),
        _ => style.write(wanted, margin),
    }
}

/// `document` holding `wanted`. `None` when it cannot be read.
pub(super) fn rewrite(document: &str, wanted: &Value) -> Option<String> {
    let root = document.trim_matches([' ', '\t', '\r', '\n']);
    let (before, after) = document.split_once(root)?;
    let patched = patch(root, wanted, &Style::of(document), "")?;
    Some(format!("{before}{patched}{after}"))
}
