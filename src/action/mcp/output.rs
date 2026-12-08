//! The output contract every ivar MCP tool answer goes through.
//!
//! An answer never floods the agent's context:
//!
//! - It is capped at `max_bytes` (default [`DEFAULT_MAX_BYTES`], at most [`HARD_MAX_BYTES`]).
//! - A cut is explicit: a second text block says how many bytes were shown and which
//!   `cursor` fetches the rest by repeating the same call.
//! - `fields` keeps only the named keys of a JSON answer. `error`, `errors`, `evidence`,
//!   `warnings` and the pagination keys always stay.
//! - `_meta["ivar/output"]` carries the measured size, `truncated` and `next_cursor` on every
//!   answer, cut or not.
//!
//! A JSON answer is cut by whole items of its largest array, so what remains parses. Any
//! other answer is cut at a line break. An error answer is never cut. Only read-only tools
//! are cut, because the cursor repeats the call; a tool that changes state reports its size
//! and is never repeated. Tools that paginate on their own (`context_inspect`,
//! `memory_read_session_observations`) keep their cursor, and the contract reports theirs.

use serde_json::{Map, Value, json};

pub(crate) const DEFAULT_MAX_BYTES: usize = 24_000;
pub(crate) const MIN_MAX_BYTES: usize = 1_000;
pub(crate) const HARD_MAX_BYTES: usize = 48_000;

/// The key of the measurement in a result's `_meta`.
pub(crate) const META_KEY: &str = "ivar/output";

/// Keys `fields` never removes: what failed, what proves it, and where the next page is.
const KEPT_KEYS: [&str; 7] = [
    "error",
    "errors",
    "evidence",
    "warnings",
    "drain_error",
    "truncated",
    "next_cursor",
];

/// Tools whose own `cursor`, `limit` and `fields` arguments the contract leaves alone.
const OWN_PAGINATION: [&str; 2] = ["context_inspect", "memory_read_session_observations"];

#[must_use]
pub(crate) fn owns_pagination(tool: &str) -> bool {
    OWN_PAGINATION.contains(&tool)
}

/// Adds `max_bytes`, `cursor` and `fields` to the input schema of a read-only tool.
pub(crate) fn declare(tool: &mut Value) {
    let name = tool.get("name").and_then(Value::as_str).unwrap_or_default();
    let read_only = tool
        .get("annotations")
        .and_then(|annotations| annotations.get("readOnlyHint"))
        == Some(&Value::Bool(true));
    if !read_only || owns_pagination(name) {
        return;
    }
    if let Some(properties) = tool
        .get_mut("inputSchema")
        .and_then(|schema| schema.get_mut("properties"))
        .and_then(Value::as_object_mut)
    {
        for (key, schema) in [
            ("max_bytes", json!({ "type": "integer" })),
            ("cursor", json!({ "type": "string" })),
            (
                "fields",
                json!({ "type": "array", "items": { "type": "string" } }),
            ),
        ] {
            properties.entry(key).or_insert(schema);
        }
    }
}

struct Request {
    cap: usize,
    cursor: Option<String>,
    fields: Option<Vec<String>>,
}

impl Request {
    fn parse(args: &Value) -> Result<Self, String> {
        let cap = match args.get("max_bytes") {
            None | Some(Value::Null) => DEFAULT_MAX_BYTES,
            Some(value) => {
                let requested = value
                    .as_u64()
                    .ok_or("`max_bytes` must be a positive integer")?;
                usize::try_from(requested)
                    .unwrap_or(usize::MAX)
                    .clamp(MIN_MAX_BYTES, HARD_MAX_BYTES)
            }
        };
        let cursor = match args.get("cursor") {
            None | Some(Value::Null) => None,
            Some(Value::String(cursor)) => Some(cursor.clone()),
            Some(_) => return Err("`cursor` must be the string a truncated answer gave".to_owned()),
        };
        let fields = match args.get("fields") {
            None | Some(Value::Null) => None,
            Some(Value::Array(names)) => Some(
                names
                    .iter()
                    .map(|name| name.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
                    .ok_or("`fields` must be a list of field names")?,
            ),
            Some(_) => return Err("`fields` must be a list of field names".to_owned()),
        };
        Ok(Self {
            cap,
            cursor,
            fields,
        })
    }
}

/// One answer after the contract: the text to send and what to say about it.
struct Page {
    text: String,
    total: usize,
    next: Option<String>,
    omitted: Option<String>,
}

/// Applies the contract to a finished `tools/call` response.
///
/// `cuttable` is true for a read-only tool, the only kind a cursor may repeat.
///
/// # Errors
///
/// The message of a malformed `max_bytes`, `cursor` or `fields`, or of a `cursor` that does
/// not belong to this answer.
pub(crate) fn apply(
    tool: &str,
    args: &Value,
    cuttable: bool,
    mut response: Value,
) -> Result<Value, String> {
    let Some(result) = response.get_mut("result").and_then(Value::as_object_mut) else {
        return Ok(response);
    };
    let failed = result.get("isError") == Some(&Value::Bool(true));
    let Some(text) = result
        .get("content")
        .and_then(|content| content.get(0))
        .and_then(|block| block.get("text"))
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return Ok(response);
    };

    let managed = cuttable && !failed && !owns_pagination(tool);
    let (meta, notice) = if managed {
        let request = Request::parse(args)?;
        let page = bound(&text, &request)?;
        let meta = measurement(&page, request.cap, request.fields.as_deref());
        let notice = page.next.as_deref().map(|next| notice_text(&page, next));
        if let Some(block) = result
            .get_mut("content")
            .and_then(|content| content.get_mut(0))
        {
            block["text"] = Value::String(page.text);
        }
        (meta, notice)
    } else {
        (own_measurement(&text), None)
    };
    if let Some(notice) = notice
        && let Some(content) = result.get_mut("content").and_then(Value::as_array_mut)
    {
        content.insert(1, json!({ "type": "text", "text": notice }));
    }
    let slot = result
        .entry("_meta")
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(slot) = slot.as_object_mut() {
        slot.insert(META_KEY.to_owned(), meta);
    }
    Ok(response)
}

fn measurement(page: &Page, cap: usize, fields: Option<&[String]>) -> Value {
    let mut meta = Map::from_iter([
        ("bytes".to_owned(), json!(page.total)),
        ("returned_bytes".to_owned(), json!(page.text.len())),
        ("max_bytes".to_owned(), json!(cap)),
        ("truncated".to_owned(), json!(page.next.is_some())),
        ("next_cursor".to_owned(), json!(page.next)),
    ]);
    if let Some(fields) = fields {
        meta.insert("fields".to_owned(), json!(fields));
    }
    Value::Object(meta)
}

/// The measurement of an answer the contract does not cut: its size, and the `truncated`
/// and `next_cursor` the tool reports itself.
fn own_measurement(text: &str) -> Value {
    let own = serde_json::from_str::<Value>(text).ok();
    let own = |key: &str| own.as_ref().and_then(|answer| answer.get(key)).cloned();
    json!({
        "bytes": text.len(),
        "returned_bytes": text.len(),
        "truncated": own("truncated").unwrap_or(Value::Bool(false)),
        "next_cursor": own("next_cursor").unwrap_or(Value::Null),
    })
}

fn notice_text(page: &Page, next: &str) -> String {
    let omitted = page
        .omitted
        .as_deref()
        .map_or_else(String::new, |what| format!(" ({what} omitted)"));
    format!(
        "ivar: answer truncated, {shown} of {total} bytes shown{omitted}. Repeat the same call \
         with cursor \"{next}\" for the rest; narrow it with `fields` or a smaller query, or \
         raise `max_bytes` (at most {HARD_MAX_BYTES}).",
        shown = page.text.len(),
        total = page.total,
    )
}

fn bound(text: &str, request: &Request) -> Result<Page, String> {
    let json = serde_json::from_str::<Value>(text)
        .ok()
        .filter(|doc| doc.is_array() || doc.is_object());
    match json {
        Some(doc) => bound_json(text, doc, request),
        // `fields` names keys and text has none, so it does not fail a text answer.
        None => bound_text(text, request),
    }
}

fn bound_text(text: &str, request: &Request) -> Result<Page, String> {
    let start = match request.cursor.as_deref() {
        None => 0,
        Some(cursor) => cursor
            .strip_prefix('b')
            .and_then(|offset| offset.parse::<usize>().ok())
            .filter(|offset| *offset <= text.len() && text.is_char_boundary(*offset))
            .ok_or_else(|| bad_cursor(cursor))?,
    };
    let rest = &text[start..];
    if rest.len() <= request.cap {
        return Ok(Page {
            text: rest.to_owned(),
            total: text.len(),
            next: None,
            omitted: None,
        });
    }
    let mut end = request.cap;
    while !rest.is_char_boundary(end) {
        end -= 1;
    }
    if let Some(line_end) = rest[..end].rfind('\n').filter(|at| *at > 0) {
        end = line_end + 1;
    }
    Ok(Page {
        text: rest[..end].to_owned(),
        total: text.len(),
        next: Some(format!("b{}", start + end)),
        omitted: Some(format!("{} bytes", rest.len() - end)),
    })
}

fn bad_cursor(cursor: &str) -> String {
    format!(
        "`cursor` \"{cursor}\" does not belong to this answer; use the `next_cursor` of the \
         previous page of the same call, or omit it"
    )
}

/// Where the pageable array sits in a JSON answer.
enum Slot {
    Root,
    Key(String),
}

fn bound_json(original: &str, doc: Value, request: &Request) -> Result<Page, String> {
    let projected = request.fields.as_ref().map(|fields| project(&doc, fields));
    let doc = projected.unwrap_or(doc);
    let pretty = original.contains('\n');
    let render = |doc: &Value| {
        if pretty {
            serde_json::to_string_pretty(doc)
        } else {
            serde_json::to_string(doc)
        }
        .unwrap_or_default()
    };
    let full = if request.fields.is_some() {
        render(&doc)
    } else {
        original.to_owned()
    };
    let total = full.len();
    if request.cursor.is_none() && full.len() <= request.cap {
        return Ok(Page {
            text: full,
            total,
            next: None,
            omitted: None,
        });
    }
    let paging = request
        .cursor
        .as_deref()
        .map(|cursor| (cursor, cursor.strip_prefix('i')));
    if let Some((cursor, None)) = paging {
        return if cursor.starts_with('b') {
            bound_text(&full, request)
        } else {
            Err(bad_cursor(cursor))
        };
    }
    let start = match paging {
        Some((cursor, Some(index))) => index.parse::<usize>().map_err(|_| bad_cursor(cursor))?,
        _ => 0,
    };
    let Some(slot) = pageable(&doc) else {
        return bound_text(&full, request);
    };
    let mut shell = doc;
    let items = take_items(&mut shell, &slot);
    if start > items.len() || (start == items.len() && start > 0) {
        return Err(bad_cursor(request.cursor.as_deref().unwrap_or_default()));
    }
    let cap = request.cap;
    let mut build = |from: usize, to: usize| {
        set_items(
            &mut shell,
            &slot,
            items.get(from..to).unwrap_or_default().to_vec(),
        );
        render(&shell)
    };
    // Each item is rendered once; a page is the empty shell plus the sum of its items.
    let depth = match slot {
        Slot::Root => 1,
        Slot::Key(_) => 2,
    };
    let base = build(0, 0).len() + if pretty { 2 * depth + 2 } else { 0 };
    let costs = item_costs(&items, pretty, depth, &render);
    let oversized = costs
        .iter()
        .enumerate()
        .any(|(i, cost)| base + cost > cap && build(i, i + 1).len() > cap);
    if oversized {
        // One item alone would exceed the cap: no whole-item page can honour it.
        return bound_text(&full, request);
    }
    let fitting = costs
        .iter()
        .skip(start)
        .scan(base, |size, cost| {
            *size += cost;
            (*size <= cap).then_some(())
        })
        .count();
    let mut end = start + fitting;
    let mut text = build(start, end.max(start + 1));
    end = end.max(start + 1);
    while text.len() > cap && end > start + 1 {
        end -= 1;
        text = build(start, end);
    }
    if end == items.len() {
        let text = if start == 0 { full } else { text };
        return Ok(Page {
            text,
            total,
            next: None,
            omitted: None,
        });
    }
    Ok(Page {
        text,
        total,
        next: Some(format!("i{end}")),
        omitted: Some(format!("{} of {} items", items.len() - end, items.len())),
    })
}

/// The bytes each item adds to a page: its rendering, its indentation and its separator.
fn item_costs(
    items: &[Value],
    pretty: bool,
    depth: usize,
    render: &dyn Fn(&Value) -> String,
) -> Vec<usize> {
    items
        .iter()
        .map(|item| {
            let alone = render(item);
            if pretty {
                let newlines = alone.bytes().filter(|byte| *byte == b'\n').count();
                alone.len() + newlines * 2 * depth + 2 * depth + 2
            } else {
                alone.len() + 1
            }
        })
        .collect()
}

fn pageable(doc: &Value) -> Option<Slot> {
    match doc {
        Value::Array(items) => (!items.is_empty()).then_some(Slot::Root),
        Value::Object(members) => members
            .iter()
            .filter(|(_, value)| value.as_array().is_some_and(|items| !items.is_empty()))
            .max_by_key(|(_, value)| value.to_string().len())
            .map(|(key, _)| Slot::Key(key.clone())),
        _ => None,
    }
}

fn take_items(doc: &mut Value, slot: &Slot) -> Vec<Value> {
    let array = match slot {
        Slot::Root => Some(doc),
        Slot::Key(key) => doc.get_mut(key),
    };
    match array {
        Some(Value::Array(items)) => std::mem::take(items),
        _ => Vec::new(),
    }
}

fn set_items(doc: &mut Value, slot: &Slot, items: Vec<Value>) {
    match slot {
        Slot::Root => *doc = Value::Array(items),
        Slot::Key(key) => {
            if let Some(member) = doc.get_mut(key) {
                *member = Value::Array(items);
            }
        }
    }
}

/// Keeps `fields` and [`KEPT_KEYS`] on the members of an object and on the objects of every
/// array it holds, whatever the array is called.
fn project(doc: &Value, fields: &[String]) -> Value {
    let keep = |key: &str| fields.iter().any(|field| field == key) || KEPT_KEYS.contains(&key);
    match doc {
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| project_item(item, fields))
                .collect(),
        ),
        Value::Object(members) => Value::Object(
            members
                .iter()
                .filter(|(key, value)| keep(key) || value.is_array())
                .map(|(key, value)| {
                    let value = match value {
                        Value::Array(items) => Value::Array(
                            items
                                .iter()
                                .map(|item| project_item(item, fields))
                                .collect(),
                        ),
                        other => other.clone(),
                    };
                    (key.clone(), value)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

fn project_item(item: &Value, fields: &[String]) -> Value {
    match item {
        Value::Object(members) => Value::Object(
            members
                .iter()
                .filter(|(key, _)| {
                    fields.iter().any(|field| field == *key) || KEPT_KEYS.contains(&key.as_str())
                })
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        ),
        other => other.clone(),
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/mcp/output.rs"]
mod tests;
