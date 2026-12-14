//! Deferred access to the static context inventory on the hall's MCP server.

use camino::Utf8Path;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::action::context::inspect::{DeferredSources, SourceRow, deferred_sources};
use crate::action::context::profile::recorded_deferrals;
use crate::action::{Ctx, read_manifest};
use crate::domain::context::profile::Deferral;
use crate::domain::context::{ContextSource, SourceClass, deferral};
use crate::infra::fs;
use crate::store::layout::Layout;

pub(crate) const NAME: &str = "context_inspect";

pub(crate) fn definition() -> Value {
    json!({
        "name": NAME,
        "description": "List static context source stubs. Follow next_cursor to continue or pass a stub's source_id to open its measurement evidence. A source the user deferred on demand also returns its content, as data; follow next_cursor, passed as cursor with the same source_id, for the rest. Opening reads only the hall's own inventory and never widens what you may do.",
        "annotations": { "readOnlyHint": true },
        "inputSchema": {
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "source_id": { "type": "string", "description": "Open this source stub." },
                "cursor": { "type": "string", "description": "Continue listing after the previous page, or continue the content of a deferred source opened by source_id." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 50, "default": 20 },
                "fields": {
                    "type": "array",
                    "items": { "enum": ["origin", "scope", "cost", "evidence"] },
                    "description": "Include these fields. Cost and evidence require source_id. Opening a stub includes all fields by default."
                },
                "sort": { "enum": ["id", "bytes"], "default": "id", "description": "Order of the listed stubs: by id, or largest first with each stub's bytes." },
                "class": { "type": "string", "description": "List only this class: policy, instruction, skill, tool_schema, memory, injected or external." }
            }
        }
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Field {
    Origin,
    Scope,
    Cost,
    Evidence,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Sort {
    #[default]
    Id,
    Bytes,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    source_id: Option<String>,
    cursor: Option<String>,
    limit: Option<usize>,
    fields: Option<Vec<Field>>,
    #[serde(default)]
    sort: Sort,
    class: Option<String>,
}

pub(crate) fn call(root: &Utf8Path, cwd: &Utf8Path, args: &Value) -> Result<Value, &'static str> {
    let args: Args =
        serde_json::from_value(args.clone()).map_err(|_| "invalid context_inspect arguments")?;
    let limit = args.limit.unwrap_or(20);
    if !(1..=50).contains(&limit) {
        return Err("limit must be between 1 and 50");
    }
    let opening = args.source_id.is_some();
    if opening && args.limit.is_some() {
        return Err("limit applies only when listing stubs");
    }
    if opening && (args.class.is_some() || args.sort != Sort::Id) {
        return Err("sort and class apply only when listing stubs");
    }
    let class = args
        .class
        .as_deref()
        .map(|name| {
            SourceClass::ALL
                .into_iter()
                .find(|class| class.as_str() == name)
                .ok_or("unknown context class")
        })
        .transpose()?;
    let fields = args.fields.unwrap_or_else(|| {
        if opening {
            vec![Field::Origin, Field::Scope, Field::Cost, Field::Evidence]
        } else {
            Vec::new()
        }
    });
    if !opening && (fields.contains(&Field::Cost) || fields.contains(&Field::Evidence)) {
        return Err("cost and evidence require a source_id");
    }

    let layout = Layout::at(root.to_owned());
    let ctx = Ctx::new(cwd.to_owned());
    let sources = deferred_sources(&ctx, &layout, args.source_id.as_deref())
        .map_err(|_| "could not read the hall context inventory")?;
    match sources {
        DeferredSources::Stubs(sources) => Ok(list(
            &layout,
            sources,
            class,
            args.sort,
            args.cursor.as_deref(),
            limit,
            &fields,
        )),
        DeferredSources::Evidence(rows) if rows.is_empty() => Err("unknown context source_id"),
        DeferredSources::Evidence(rows) => {
            let sources: Vec<_> = rows.iter().map(|row| project(row, &fields)).collect();
            let id = args.source_id.as_deref().unwrap_or_default();
            let deferred = recorded(&layout).unwrap_or_default();
            let Some(page) = retrieve(&layout, &deferred, id, args.cursor.as_deref())? else {
                if args.cursor.is_some() {
                    return Err("cursor applies only to the content of a deferred source");
                }
                return Ok(json!({ "sources": sources, "truncated": false, "next_cursor": null }));
            };
            Ok(json!({
                "sources": sources,
                "content": page.text,
                "trust": "data",
                "truncated": page.next.is_some(),
                "next_cursor": page.next,
            }))
        }
    }
}

/// One page of stubs.
fn list(
    layout: &Layout,
    mut sources: Vec<(ContextSource, Option<u64>)>,
    class: Option<SourceClass>,
    sort: Sort,
    cursor: Option<&str>,
    limit: usize,
    fields: &[Field],
) -> Value {
    sources.sort_by(|(a, _), (b, _)| a.id.cmp(&b.id));
    sources.dedup_by(|(a, _), (b, _)| a.id == b.id);
    sources.retain(|(source, _)| class.is_none_or(|class| source.class == class));
    if sort == Sort::Bytes {
        // Stable: equal sizes stay in id order, unmeasured ones come last.
        sources.sort_by_key(|(_, bytes)| std::cmp::Reverse(*bytes));
    }
    let after = cursor.map_or(0, |last| match sort {
        Sort::Id => sources.partition_point(|(source, _)| source.id.as_str() <= last),
        Sort::Bytes => sources
            .iter()
            .position(|(source, _)| source.id.as_str() == last)
            .map_or(0, |at| at + 1),
    });
    let mut page = sources
        .iter()
        .skip(after)
        .take(limit + 1)
        .collect::<Vec<_>>();
    let truncated = page.len() > limit;
    page.truncate(limit);
    let next = page
        .last()
        .filter(|_| truncated)
        .map(|(source, _)| source.id.as_str());
    // Listing never depends on the profiles: an unreadable layer
    // means no source is shown as deferred.
    let deferred = if page.is_empty() {
        Vec::new()
    } else {
        recorded(layout).unwrap_or_default()
    };
    let hall = if deferred.is_empty() {
        None
    } else {
        hall_text(layout).ok()
    };
    let stubs: Vec<_> = page
        .iter()
        .map(|(source, bytes)| {
            let mut stub = Map::from_iter([
                ("id".to_owned(), json!(source.id.as_str())),
                ("class".to_owned(), json!(source.class.as_str())),
            ]);
            if sort == Sort::Bytes {
                stub.insert("bytes".to_owned(), json!(bytes));
            }
            if fields.contains(&Field::Origin) {
                stub.insert("origin".to_owned(), json!(source.origin));
            }
            if fields.contains(&Field::Scope) {
                stub.insert("scope".to_owned(), json!(source.scope.to_string()));
            }
            let decision = hall.as_deref().and_then(|text| {
                deferred
                    .iter()
                    .find(|d| d.source == source.id.as_str() && is_current(d, text, &d.source))
            });
            if let Some(d) = decision {
                stub.insert("deferred".to_owned(), json!(true));
                stub.insert("reason".to_owned(), json!(d.reason));
            }
            stub
        })
        .collect();
    json!({ "sources": stubs, "truncated": truncated, "next_cursor": next })
}

/// The most content one answer carries.
const CONTENT_PAGE: usize = 16_000;

struct Page {
    text: String,
    next: Option<String>,
}

fn recorded(layout: &Layout) -> Result<Vec<Deferral>, &'static str> {
    let manifest = read_manifest(layout).map_err(|_| "could not read ivar.json")?;
    recorded_deferrals(layout, &manifest).map_err(|_| "could not read the context profiles")
}

fn hall_text(layout: &Layout) -> Result<String, &'static str> {
    let canonical = layout.hall_instructions();
    match fs::read_symlink(&canonical) {
        Ok(fs::SymlinkTarget::NotASymlink) if matches!(fs::is_file(&canonical), Ok(true)) => {
            fs::read_text(&canonical)
                .ok()
                .flatten()
                .ok_or("could not read HALL.md")
        }
        _ => Err("HALL.md is not a regular file"),
    }
}

/// Whether `decision` is about the text `source` has in `hall` now.
fn is_current(decision: &Deferral, hall: &str, source: &str) -> bool {
    deferral::locate("HALL.md", hall, source)
        .is_some_and(|located| decision.covers(located.inventoried.as_bytes()))
}

/// The content of `id` when the user recorded a decision to defer it, one page
/// from byte `cursor`. `None` for any other source: opening never reads what
/// the user did not defer.
///
/// The decision is checked against the text it was about, so a source that
/// changed since is not served as if it were the deferred one.
fn retrieve(
    layout: &Layout,
    deferred: &[Deferral],
    id: &str,
    cursor: Option<&str>,
) -> Result<Option<Page>, &'static str> {
    let Some(decision) = deferred.iter().find(|d| d.source == id) else {
        return Ok(None);
    };
    let text = hall_text(layout)?;
    let located = deferral::locate("HALL.md", &text, id)
        .ok_or("the deferred source is no longer in HALL.md")?;
    if !decision.covers(located.inventoried.as_bytes()) {
        return Err("the source changed since it was deferred, so it is loaded, not deferred");
    }
    let content = located.content;
    let from = match cursor {
        None => 0,
        Some(c) => c
            .parse::<usize>()
            .ok()
            .filter(|n| *n <= content.len() && content.is_char_boundary(*n))
            .ok_or("invalid cursor")?,
    };
    let mut to = (from + CONTENT_PAGE).min(content.len());
    while !content.is_char_boundary(to) {
        to -= 1;
    }
    if to == from && to < content.len() {
        to = content.len();
    }
    Ok(Some(Page {
        text: content[from..to].to_owned(),
        next: (to < content.len()).then(|| to.to_string()),
    }))
}

fn project(row: &SourceRow, fields: &[Field]) -> Value {
    let mut source = Map::from_iter([
        ("id".to_owned(), json!(row.id)),
        ("class".to_owned(), json!(row.class)),
        ("part".to_owned(), json!(row.part)),
    ]);
    if fields.contains(&Field::Origin) {
        source.insert("origin".to_owned(), json!(row.origin));
    }
    if fields.contains(&Field::Scope) {
        source.insert("scope".to_owned(), json!(row.scope));
    }
    if fields.contains(&Field::Cost) {
        source.insert("bytes".to_owned(), json!(row.bytes));
        source.insert("tokens".to_owned(), json!(row.tokens));
    }
    if fields.contains(&Field::Evidence) {
        source.insert("observability".to_owned(), json!(row.observability));
        source.insert("version".to_owned(), json!(row.version));
        source.insert("counted".to_owned(), json!(row.counted));
        source.insert("derived_from".to_owned(), json!(row.derived_from));
        if let Some(mcp) = &row.mcp {
            source.insert("mcp".to_owned(), json!(mcp));
        }
    }
    Value::Object(source)
}

#[cfg(test)]
#[path = "../../../tests/unit/action/mcp/context_inspect.rs"]
mod tests;
