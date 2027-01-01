use serde_json::{Value, json};

use super::KIND_DEFINITIONS;

fn read_only(name: &str, description: &str, properties: &Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "annotations": { "readOnlyHint": true },
        "inputSchema": { "type": "object", "properties": properties, "required": required }
    })
}

pub(super) fn definitions() -> Vec<Value> {
    let mut query = read_only(
        "memory_query",
        "Search the hall's memory pages (decisions, gotchas, procedures, concepts, preferences, product and update pages) and, as a fallback in a separate section, captured observations. Without `query` (or with blank text or `*`) it lists the pages that pass the filters instead: pinned first, then the most recently modified. Call it before proposing architecture or when the user refers to earlier work.",
        &json!({
            "query": { "type": "string", "description": "What to look for. Omit it to list pages" },
            "kind": { "type": "array", "items": { "type": "string" }, "description": "Restrict to these page kinds" },
            "tier": { "type": "string", "enum": ["semantic", "procedural", "episodic", "working"], "description": "Restrict to one tier" },
            "tag": { "type": "string", "description": "Restrict to pages with this tag" },
            "limit": { "type": "integer", "description": "Maximum pages (default 10, maximum 20)" },
            "include_expired": { "type": "boolean", "description": "Also return expired pages" },
            "feature": { "type": "string", "description": "The feature this call belongs to. Needed only when the MCP server was started outside a feature session; a bound session keeps its own feature and a different value is an error" }
        }),
        &[],
    );
    if let Some(tool) = query.as_object_mut() {
        tool.insert("_meta".to_owned(), json!({ "anthropic/alwaysLoad": true }));
    }
    vec![
        query,
        read_only(
            "memory_status",
            "Health and counts of the hall memory: observations, spool, retention and indexed pages.",
            &json!({}),
            &[],
        ),
        read_only(
            "memory_read_page",
            "Read one memory page in full: frontmatter fields and body.",
            &json!({
                "path": { "type": "string", "description": "Page path, as memory_query shows it (docs/memory/<kind>/<slug>.md)" }
            }),
            &["path"],
        ),
        read_only(
            "memory_recent",
            "Newest captured observations first, each with a one-line summary. Pending spool is drained before reading.",
            &json!({
                "limit": { "type": "integer", "description": "Maximum observations (default 20, maximum 100)" },
                "source_event": { "type": "string", "description": "Only observations whose source event starts with this prefix, such as delivery." },
                "feature": { "type": "string", "description": "Only observations of this feature" }
            }),
            &[],
        ),
        read_only(
            "memory_read_session_observations",
            "Read the captured observations of one session, oldest first, a page at a time. Pass next_cursor back as cursor for the next page.",
            &json!({
                "session": { "type": "string", "description": "Session id or native session id" },
                "limit": { "type": "integer", "description": "Maximum observations (default 50, maximum 100)" },
                "cursor": { "type": "integer", "description": "next_cursor of the previous page" }
            }),
            &["session"],
        ),
        write_page(),
        patch_page(),
        delete_page(),
        read_only(
            "memory_lint",
            "Check shared and personal pages for unknown kinds or fields, misplaced files, invalid frontmatter and broken links. Warns on undeclared repos and required personal preferences. Returns path, code, severity and message.",
            &json!({}),
            &[],
        ),
        review(),
    ]
}

fn review() -> Value {
    json!({
        "name": "memory_review",
        "description": "Review the memory of this session's feature (or of `feature`, when the server is not bound to one) before delivery. Without arguments it lists the pages written in the feature, the gaps (a failed tool without a gotcha, no update page, an analysis approved without a memory_query) and the durable pages the feature's diff may have made stale (`stale`). `preexisting_broken` lists broken anchors the diff did not cause; it is informational and needs no verdict. Records of a past delivery, the `update` pages and the decisions tagged `follow-ups`, are never listed in `stale` or `preexisting_broken`; if the page tags cannot be read, those decisions are listed, with a warning. With confirm: true it records memory.reviewed, which `ivar feature deliver` requires; every page in `stale` needs a verdict. Gaps never block the confirmation.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "feature": { "type": "string", "description": "The feature to review. Needed when the MCP server was started outside a feature session (a T3 thread, OMP, a converted discovery); a bound session keeps its own feature and a different value is an error" },
                "confirm": { "type": "boolean", "description": "Record the review as memory.reviewed" },
                "stale": {
                    "type": "array",
                    "description": "One verdict per possibly stale page",
                    "items": {
                        "type": "object",
                        "properties": {
                            "path": { "type": "string" },
                            "verdict": { "type": "string", "enum": ["updated", "still_valid"] }
                        },
                        "required": ["path", "verdict"]
                    }
                },
                "not_required": { "type": "string", "description": "Why the feature needs no page; refused when it wrote one" }
            },
            "required": []
        }
    })
}

fn write_page() -> Value {
    json!({
        "name": "memory_write_page",
        "description": format!("Write a page under docs/memory/<kind>/. Never commits; with no ivar session a shared page starts `ivar hall sync` in the background. A `preference` is personal by default (.ivar/memory-local/preference/, never committed); pass `visibility: \"shared\"` for docs/memory/preference/. Kinds: {KIND_DEFINITIONS}. `replace: true` on an `update` is refused after delivery, for another feature's page and without a feature. The kind `session` is refused: only the consolidation writes it."),
        "annotations": { "readOnlyHint": false },
        "inputSchema": {
            "type": "object",
            "properties": {
                "kind": { "type": "string", "description": "Page kind" },
                "title": { "type": "string", "description": "Page title; the slug derives from it" },
                "body": { "type": "string", "description": "Markdown body" },
                "slug": { "type": "string", "description": "Kebab-case slug; defaults to the title. Product and update pages get their NNN- number from the tool, so omit it" },
                "tags": { "type": "array", "items": { "type": "string" } },
                "pinned": { "type": "boolean" },
                "relations": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": { "type": { "type": "string" }, "target": { "type": "string", "description": "The related page: `<kind>/<slug>` or its path, `docs/memory/<kind>/<slug>.md`" } },
                        "required": ["type", "target"]
                    }
                },
                "repos": { "type": ["array", "null"], "items": { "type": "string" }, "description": "Preference only. Repo names from ivar.json. Omit, null or [] for all repos" },
                "required": { "type": ["boolean", "null"], "description": "Shared preference only. True beats a personal page on the same point. Default false" },
                "expires_at": { "type": "string", "description": "RFC 3339 expiry" },
                "visibility": { "type": "string", "enum": ["personal", "shared"], "description": "Only for `preference`: `personal` (default) writes .ivar/memory-local/preference/<slug>.md outside git, `shared` writes docs/memory/preference/<slug>.md" },
                "replace": { "type": "boolean", "description": "Overwrite an existing page of the same path (default false). For product and update pages it overwrites the page with the same slug, whatever its number. An `update` is replaceable only by the feature that wrote it, before that feature is delivered" },
                "feature": { "type": "string", "description": "The feature this call belongs to. Needed only when the MCP server was started outside a feature session; a bound session keeps its own feature and a different value is an error" }
            },
            "required": ["kind", "title"]
        }
    })
}

fn patch_page() -> Value {
    json!({
        "name": "memory_patch_page",
        "description": "Edit a durable or session page. Replace exact body text with old/new or edit metadata. Kind and title are fixed. `new` needs `old`. Refuses `update` pages. Session pages only allow pinned and expires_at. Never commits; outside an ivar session shared edits start background `ivar hall sync`.",
        "annotations": { "readOnlyHint": false },
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Page path (docs/memory/<kind>/<slug>.md, .ivar/memory-local/preference/<slug>.md or .ivar/memory/session/<id>.md)" },
                "old": { "type": "string", "description": "Body text to replace; must appear exactly once" },
                "new": { "type": "string", "description": "Replacement text (default empty)" },
                "tags": { "type": "array", "items": { "type": "string" } },
                "pinned": { "type": "boolean" },
                "relations": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": { "type": { "type": "string" }, "target": { "type": "string", "description": "The related page: `<kind>/<slug>` or its path, `docs/memory/<kind>/<slug>.md`" } },
                        "required": ["type", "target"]
                    }
                },
                "repos": { "type": ["array", "null"], "items": { "type": "string" }, "description": "Preference only. Repo names from ivar.json. [] clears; null keeps" },
                "required": { "type": ["boolean", "null"], "description": "Shared preference only. True beats personal on the same point. False clears; null keeps" },
                "expires_at": { "type": ["string", "null"], "description": "RFC 3339 expiry; null removes it" },
                "feature": { "type": "string", "description": "The feature this call belongs to. Needed only when the MCP server was started outside a feature session; a bound session keeps its own feature and a different value is an error" }
            },
            "required": ["path"]
        }
    })
}

fn delete_page() -> Value {
    json!({
        "name": "memory_delete_page",
        "description": "Delete one durable page file, shared or personal. Never commits; with no ivar session a shared page starts `ivar hall sync` in the background. Refuses `update` pages, which belong to the delivery record.",
        "annotations": { "readOnlyHint": false, "destructiveHint": true },
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Page path (docs/memory/<kind>/<slug>.md or .ivar/memory-local/preference/<slug>.md)" },
                "feature": { "type": "string", "description": "The feature this call belongs to. Needed only when the MCP server was started outside a feature session; a bound session keeps its own feature and a different value is an error" }
            },
            "required": ["path"]
        }
    })
}
