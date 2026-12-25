//! `memory_write_page` writing a new page. The shared helpers of the page tool
//! tests live here; replace, patch, delete and confinement have their own files.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::{Value, json};

use super::*;
use crate::store::layout::Layout;
use crate::test_support::seeded_hall;

pub(super) fn page(layout: &Layout, rel: &str, text: &str) {
    let path = layout.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

pub(super) fn source(layout: &Layout, rel: &str) -> String {
    std::fs::read_to_string(layout.root().join(rel)).unwrap()
}

pub(super) fn call_json(layout: &Layout, name: &str, args: Value) -> Value {
    serde_json::from_str(&call(layout, name, &args).unwrap()).unwrap()
}

/// `out` with its `hash` checked to be a SHA-256 in hex and replaced by
/// `"<sha256>"`, so the rest of the answer compares whole.
pub(super) fn hashed(mut out: Value) -> Value {
    let hash = out["hash"].as_str().unwrap();
    assert!(
        hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "{hash}"
    );
    out["hash"] = json!("<sha256>");
    out
}

pub(super) fn files(layout: &Layout, kind: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(layout.root().join("docs/memory").join(kind))
        .map(|dir| {
            dir.map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn hall() -> (tempfile::TempDir, Layout) {
    let (guard, root) = seeded_hall();
    (guard, Layout::at(root))
}

#[test]
fn a_page_is_written_at_its_slug_and_answers_its_path() {
    let (_guard, layout) = hall();

    let out = call_json(
        &layout,
        "memory_write_page",
        json!({"kind": "gotcha", "title": "Shadow tables", "body": "v1"}),
    );

    assert_eq!(
        hashed(out),
        json!({
            "path": "docs/memory/gotcha/shadow-tables.md",
            "hash": "<sha256>", "indexed": true, "similar": []
        })
    );
    assert_eq!(
        source(&layout, "docs/memory/gotcha/shadow-tables.md"),
        "---\ntitle: \"Shadow tables\"\n---\nv1\n"
    );
}

#[test]
fn an_explicit_slug_names_the_file() {
    let (_guard, layout) = hall();

    let out = call_json(
        &layout,
        "memory_write_page",
        json!({"kind": "decision", "title": "Pick one", "slug": "pick-a"}),
    );

    assert_eq!(out["path"], "docs/memory/decision/pick-a.md");
}

#[test]
fn an_update_gets_the_next_number_counting_cleanup_records_and_is_queryable_at_once() {
    let (_guard, layout) = hall();
    page(
        &layout,
        "docs/memory/update/138-delivery-events.md",
        "# Delivery\n",
    );
    page(
        &layout,
        "docs/memory/update/139-memory-pages.cleanup.json",
        "{}",
    );

    let out = call_json(
        &layout,
        "memory_write_page",
        json!({"kind": "update", "title": "Memory MCP", "body": "Slice 5 landed.\n"}),
    );
    let found = call_json(&layout, "memory_query", json!({"query": "slice landed"}));

    assert_eq!(out["path"], "docs/memory/update/140-memory-mcp.md");
    assert_eq!(
        found["pages"][0]["path"],
        "docs/memory/update/140-memory-mcp.md"
    );
}

#[test]
fn a_page_after_page_999_gets_number_1000() {
    let (_guard, layout) = hall();
    page(&layout, "docs/memory/product/999-last.md", "# Last\n");

    let out = call_json(
        &layout,
        "memory_write_page",
        json!({"kind": "product", "title": "Pricing"}),
    );

    assert_eq!(out["path"], "docs/memory/product/1000-pricing.md");
}

#[test]
fn a_page_after_page_1000_gets_number_1001() {
    let (_guard, layout) = hall();
    page(
        &layout,
        "docs/memory/product/1000-pricing.md",
        "# Pricing\n",
    );

    let out = call_json(
        &layout,
        "memory_write_page",
        json!({"kind": "product", "title": "Billing"}),
    );

    assert_eq!(out["path"], "docs/memory/product/1001-billing.md");
}

#[test]
fn an_existing_page_is_refused_with_its_path() {
    let (_guard, layout) = hall();
    let first = json!({"kind": "gotcha", "title": "Shadow tables", "body": "v1\n"});
    call_json(&layout, "memory_write_page", first);

    let error = call(
        &layout,
        "memory_write_page",
        &json!({"kind": "gotcha", "title": "Shadow tables", "body": "v2\n"}),
    )
    .unwrap_err();

    assert_eq!(
        error,
        "`docs/memory/gotcha/shadow-tables.md` already exists; pass `replace: true` to overwrite it"
    );
    assert_eq!(
        source(&layout, "docs/memory/gotcha/shadow-tables.md"),
        "---\ntitle: \"Shadow tables\"\n---\nv1\n"
    );
}

#[test]
fn a_near_equal_title_in_the_same_kind_writes_and_reports_similar() {
    let (_guard, layout) = hall();
    call_json(
        &layout,
        "memory_write_page",
        json!({"kind": "gotcha", "title": "FTS shadow tables break doctor"}),
    );

    let out = call_json(
        &layout,
        "memory_write_page",
        json!({"kind": "gotcha", "title": "FTS shadow tables break the doctor"}),
    );

    assert_eq!(
        hashed(out),
        json!({
            "path": "docs/memory/gotcha/fts-shadow-tables-break-the-doctor.md",
            "hash": "<sha256>", "indexed": true,
            "similar": [{
                "path": "docs/memory/gotcha/fts-shadow-tables-break-doctor.md",
                "title": "FTS shadow tables break doctor"
            }]
        })
    );
}

#[test]
fn a_session_page_is_refused_and_nothing_is_created() {
    let (_guard, layout) = hall();

    let error = call(
        &layout,
        "memory_write_page",
        &json!({"kind": "session", "title": "x"}),
    )
    .unwrap_err();

    assert_eq!(
        error,
        "`session` pages are written by the consolidation, not by this tool"
    );
    assert!(!layout.root().join("docs/memory").exists());
}

#[test]
fn an_unknown_kind_is_refused_and_nothing_is_created() {
    let (_guard, layout) = hall();

    let error = call(
        &layout,
        "memory_write_page",
        &json!({"kind": "nope", "title": "x"}),
    )
    .unwrap_err();

    assert_eq!(error, "unknown page kind `nope`");
    assert!(!layout.root().join("docs/memory").exists());
}

#[test]
fn a_missing_title_is_refused_and_nothing_is_created() {
    let (_guard, layout) = hall();

    let error = call(&layout, "memory_write_page", &json!({"kind": "decision"})).unwrap_err();

    assert_eq!(error, "`title` is required");
    assert!(!layout.root().join("docs/memory").exists());
}

#[test]
fn an_invalid_slug_is_refused_and_nothing_is_created() {
    let (_guard, layout) = hall();

    let error = call(
        &layout,
        "memory_write_page",
        &json!({"kind": "decision", "title": "x", "slug": "../escape"}),
    )
    .unwrap_err();

    assert_eq!(error, "`../escape` is not a kebab-case ASCII slug");
    assert!(!layout.root().join("docs/memory").exists());
}

#[test]
fn concurrent_writers_never_share_a_number() {
    let (_guard, layout) = hall();

    let mut paths: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let layout = Layout::at(layout.root().to_path_buf());
                scope.spawn(move || {
                    let out = call_json(
                        &layout,
                        "memory_write_page",
                        json!({"kind": "update", "title": "Same title"}),
                    );
                    out["path"].as_str().unwrap().to_owned()
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    paths.sort();

    assert_eq!(
        paths,
        [
            "docs/memory/update/001-same-title.md",
            "docs/memory/update/002-same-title.md",
            "docs/memory/update/003-same-title.md",
            "docs/memory/update/004-same-title.md",
        ]
    );
}

#[test]
fn a_relation_written_as_a_path_is_stored_as_it_came() {
    let (_guard, layout) = hall();

    call_json(
        &layout,
        "memory_write_page",
        json!({
            "kind": "decision", "title": "Pick one",
            "relations": [{"type": "see", "target": "docs/memory/gotcha/not-yet.md"}]
        }),
    );

    assert_eq!(
        source(&layout, "docs/memory/decision/pick-one.md"),
        "---\ntitle: \"Pick one\"\nrelations:\n  - type: \"see\"\n    \
         target: \"docs/memory/gotcha/not-yet.md\"\n---\n"
    );
}

#[test]
fn a_bad_relation_is_refused_and_nothing_is_created() {
    let (_guard, layout) = hall();

    for (relations, expected) in [
        (json!([{"target": "gotcha/x"}]), "a relation needs"),
        (json!([{"type": "see"}]), "a relation needs"),
        (json!([{"type": "see", "target": "x"}]), "names no page"),
        (json!("gotcha/x"), "must be a list"),
    ] {
        let error = call(
            &layout,
            "memory_write_page",
            &json!({"kind": "decision", "title": "x", "relations": relations}),
        )
        .unwrap_err();

        assert!(error.contains(expected), "{error}");
        assert!(!layout.root().join("docs/memory").exists());
    }
}
