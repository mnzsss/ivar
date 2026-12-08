//! Deferred access to the static context inventory on the hall's MCP server.

use camino::Utf8Path;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::action::Ctx;
use crate::action::context::inspect::{DeferredSources, SourceRow, deferred_sources};
use crate::store::layout::Layout;

pub(crate) const NAME: &str = "context_inspect";

pub(crate) fn definition() -> Value {
    json!({
        "name": NAME,
        "description": "List static context source stubs. Follow next_cursor to continue or pass a stub's source_id to open its measurement evidence.",
        "annotations": { "readOnlyHint": true },
        "inputSchema": {
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "source_id": { "type": "string", "description": "Open this source stub." },
                "cursor": { "type": "string", "description": "Continue listing after the previous page." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 50, "default": 20 },
                "fields": {
                    "type": "array",
                    "items": { "enum": ["origin", "scope", "cost", "evidence"] },
                    "description": "Include these fields. Cost and evidence require source_id. Opening a stub includes all fields by default."
                }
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    source_id: Option<String>,
    cursor: Option<String>,
    limit: Option<usize>,
    fields: Option<Vec<Field>>,
}

pub(crate) fn call(root: &Utf8Path, cwd: &Utf8Path, args: &Value) -> Result<Value, &'static str> {
    let args: Args =
        serde_json::from_value(args.clone()).map_err(|_| "invalid context_inspect arguments")?;
    let limit = args.limit.unwrap_or(20);
    if !(1..=50).contains(&limit) {
        return Err("limit must be between 1 and 50");
    }
    let opening = args.source_id.is_some();
    if opening && (args.cursor.is_some() || args.limit.is_some()) {
        return Err("cursor and limit apply only when listing stubs");
    }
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
        DeferredSources::Stubs(mut sources) => {
            sources.sort_by(|a, b| a.id.cmp(&b.id));
            sources.dedup_by(|a, b| a.id == b.id);
            let mut page = sources
                .iter()
                .filter(|source| {
                    args.cursor
                        .as_deref()
                        .is_none_or(|last| source.id.as_str() > last)
                })
                .take(limit + 1)
                .collect::<Vec<_>>();
            let truncated = page.len() > limit;
            page.truncate(limit);
            let next = page
                .last()
                .filter(|_| truncated)
                .map(|source| source.id.as_str());
            let stubs: Vec<_> = page
                .iter()
                .map(|source| {
                    let mut stub = Map::from_iter([
                        ("id".to_owned(), json!(source.id.as_str())),
                        ("class".to_owned(), json!(source.class.as_str())),
                    ]);
                    if fields.contains(&Field::Origin) {
                        stub.insert("origin".to_owned(), json!(source.origin));
                    }
                    if fields.contains(&Field::Scope) {
                        stub.insert("scope".to_owned(), json!(source.scope.to_string()));
                    }
                    stub
                })
                .collect();
            Ok(json!({ "sources": stubs, "truncated": truncated, "next_cursor": next }))
        }
        DeferredSources::Evidence(rows) if rows.is_empty() => Err("unknown context source_id"),
        DeferredSources::Evidence(rows) => {
            let sources: Vec<_> = rows.iter().map(|row| project(row, &fields)).collect();
            Ok(json!({ "sources": sources, "truncated": false, "next_cursor": null }))
        }
    }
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
