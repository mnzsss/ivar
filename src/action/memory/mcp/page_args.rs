//! A page's text and frontmatter, built from the arguments of a page tool.

use serde_json::{Map, Value, json};

use crate::action::memory::page_file::render_meta;
use crate::domain::memory_page::{PageMeta, Relation};
use crate::infra::frontmatter;

pub(super) fn body_arg(args: &Value) -> String {
    let body = args.get("body").and_then(Value::as_str).unwrap_or("");
    if body.is_empty() || body.ends_with('\n') {
        body.to_owned()
    } else {
        format!("{body}\n")
    }
}

pub(super) fn apply_metadata(meta: &mut PageMeta, args: &Value) {
    if let Some(tags) = args.get("tags").and_then(Value::as_array) {
        meta.tags = tags
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
    }
    if let Some(pinned) = args.get("pinned").and_then(Value::as_bool) {
        meta.pinned = pinned;
    }
    if let Some(relations) = args.get("relations").and_then(Value::as_array) {
        meta.relations = relations
            .iter()
            .filter_map(|relation| {
                Some(Relation {
                    kind: relation.get("type")?.as_str()?.to_owned(),
                    target: relation.get("target")?.as_str()?.to_owned(),
                })
            })
            .collect();
    }
    match args.get("expires_at") {
        Some(Value::String(expires_at)) => meta.expires_at = Some(expires_at.clone()),
        Some(Value::Null) => meta.expires_at = None,
        _ => {}
    }
}

pub(super) fn render(title: &str, args: &Value, body: &str) -> String {
    let mut meta = PageMeta::default();
    apply_metadata(&mut meta, args);
    render_meta(Some(title), &meta, body)
}

pub(super) fn patched_fields(source: &str, meta: &PageMeta) -> Result<Map<String, Value>, String> {
    let mut fields: Map<String, Value> =
        frontmatter::parse(source).map_err(|error| error.to_string())?;
    let mut set = |key: &str, value: Option<Value>| match value {
        Some(value) => fields.insert(key.to_owned(), value),
        None => fields.remove(key),
    };
    set("tags", (!meta.tags.is_empty()).then(|| json!(meta.tags)));
    set("pinned", meta.pinned.then_some(Value::Bool(true)));
    set(
        "relations",
        (!meta.relations.is_empty()).then(|| {
            meta.relations
                .iter()
                .map(|relation| json!({"type": relation.kind, "target": relation.target}))
                .collect()
        }),
    );
    set("expires_at", meta.expires_at.as_ref().map(|at| json!(at)));
    Ok(fields)
}

/// `body` with its one occurrence of `old` replaced by `new`; an error when
/// `old` appears zero or several times.
pub(super) fn replace_once(body: &str, old: &str, new: &str) -> Result<String, String> {
    let found = body.matches(old).count();
    if found != 1 {
        return Err(format!(
            "`old` must appear exactly once in the body (found {found})"
        ));
    }
    Ok(body.replacen(old, new, 1))
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/memory/mcp_page_args.rs"]
mod tests;
