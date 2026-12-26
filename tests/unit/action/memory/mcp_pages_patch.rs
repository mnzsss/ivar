//! `memory_patch_page`.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::json;

use super::page_tests::{call_json, hashed, page, source};
use crate::action::memory::mcp::{MemoryCaller, call, call_as};
use crate::domain::name::FeatureName;
use crate::store::layout::Layout;
use crate::test_support::seeded_hall;

const DECISION: &str = "docs/memory/decision/pick-one.md";

fn seeded() -> (tempfile::TempDir, Layout) {
    let (guard, root) = seeded_hall();
    let layout = Layout::at(root);
    call_json(
        &layout,
        "memory_write_page",
        json!({"kind": "decision", "title": "Pick one", "body": "Use A because A.\n", "tags": ["old"]}),
    );
    (guard, layout)
}

#[test]
fn patch_replaces_one_exact_occurrence_and_keeps_the_frontmatter() {
    let (_guard, layout) = seeded();

    let out = call_json(
        &layout,
        "memory_patch_page",
        json!({"path": DECISION, "old": "because A", "new": "because B"}),
    );

    assert_eq!(
        hashed(out),
        json!({"path": DECISION, "hash": "<sha256>", "indexed": true})
    );
    assert_eq!(
        source(&layout, DECISION),
        "---\ntitle: \"Pick one\"\ntags: [\"old\"]\n---\nUse A because B.\n"
    );
}

#[test]
fn patch_edits_only_the_body_when_the_same_text_is_in_the_frontmatter() {
    let (_guard, layout) = seeded();
    page(
        &layout,
        "docs/memory/decision/flag.md",
        "---\npinned: true\n---\ntrue\n",
    );

    call_json(
        &layout,
        "memory_patch_page",
        json!({"path": "docs/memory/decision/flag.md", "old": "true", "new": "false"}),
    );

    assert_eq!(
        source(&layout, "docs/memory/decision/flag.md"),
        "---\npinned: true\n---\nfalse\n"
    );
}

#[test]
fn patch_refuses_text_that_appears_twice_and_changes_nothing() {
    let (_guard, layout) = seeded();

    let error = call(
        &layout,
        "memory_patch_page",
        &json!({"path": DECISION, "old": "A", "new": "B"}),
    )
    .unwrap_err();

    assert_eq!(
        error,
        "`old` must appear exactly once in the body (found 2)"
    );
    assert_eq!(
        source(&layout, DECISION),
        "---\ntitle: \"Pick one\"\ntags: [\"old\"]\n---\nUse A because A.\n"
    );
}

#[test]
fn patch_changes_metadata_and_keeps_the_title_and_body() {
    let (_guard, layout) = seeded();

    call_json(
        &layout,
        "memory_patch_page",
        json!({"path": DECISION, "tags": ["new"], "pinned": true}),
    );

    assert_eq!(
        source(&layout, DECISION),
        "---\npinned: true\ntags:\n- new\ntitle: Pick one\n---\nUse A because A.\n"
    );
}

#[test]
fn patch_with_new_but_no_old_names_both_arguments() {
    let (_guard, layout) = seeded();

    let error = call(
        &layout,
        "memory_patch_page",
        &json!({"path": DECISION, "new": "B"}),
    )
    .unwrap_err();

    assert_eq!(
        error,
        "`new` needs `old`: pass both to replace a piece of the body"
    );
}

#[test]
fn patch_of_a_missing_page_names_it() {
    let (_guard, layout) = seeded();

    let error = call(
        &layout,
        "memory_patch_page",
        &json!({"path": "docs/memory/decision/missing.md", "old": "a", "new": "b"}),
    )
    .unwrap_err();

    assert!(
        error.starts_with("could not read `docs/memory/decision/missing.md`: "),
        "{error}"
    );
}

#[test]
fn patch_of_an_update_without_a_feature_is_refused() {
    let (_guard, layout) = seeded();
    call_json(
        &layout,
        "memory_write_page",
        json!({"kind": "update", "title": "Shipped", "body": "Done.\n"}),
    );

    let error = call(
        &layout,
        "memory_patch_page",
        &json!({"path": "docs/memory/update/001-shipped.md", "old": "Done", "new": "Undone"}),
    )
    .unwrap_err();

    assert_eq!(
        error,
        "`update` pages belong to the delivery record and cannot be patched"
    );
}

#[test]
fn patch_of_the_update_its_own_feature_wrote_is_refused() {
    let (_guard, layout) = seeded();
    let who = MemoryCaller {
        session: Some("s1".to_owned()),
        feature: Some(FeatureName::new("checkout").unwrap()),
        ..MemoryCaller::default()
    };
    call_as(
        &layout,
        "memory_write_page",
        &json!({"kind": "update", "title": "Shipped", "body": "v1\n"}),
        &who,
    )
    .unwrap();

    let error = call_as(
        &layout,
        "memory_patch_page",
        &json!({"path": "docs/memory/update/001-shipped.md", "old": "v1", "new": "v2"}),
        &who,
    )
    .unwrap_err();

    assert_eq!(
        error,
        "`update` pages belong to the delivery record and cannot be patched"
    );
}

const BAD_RELATION: &str = "---\nrelations:\n  - type: see\n    target: nowhere\n---\nBody.\n";
const BAD_PAGE: &str = "docs/memory/decision/bad.md";

#[test]
fn patch_refuses_a_bad_relation_and_changes_nothing() {
    let (_guard, layout) = seeded();
    let before = source(&layout, DECISION);

    for (relations, expected) in [
        (json!([{"target": "gotcha/x"}]), "a relation needs"),
        (json!([{"type": "see"}]), "a relation needs"),
        (json!([{"type": "see", "target": "x"}]), "names no page"),
        (json!({}), "must be a list"),
    ] {
        let error = call(
            &layout,
            "memory_patch_page",
            &json!({"path": DECISION, "old": "because A", "new": "because B", "relations": relations}),
        )
        .unwrap_err();

        assert!(error.contains(expected), "{error}");
        assert_eq!(source(&layout, DECISION), before);
    }
}

#[test]
fn patch_without_relations_works_on_a_page_with_a_bad_one() {
    let (_guard, layout) = seeded();
    page(&layout, BAD_PAGE, BAD_RELATION);

    call_json(
        &layout,
        "memory_patch_page",
        json!({"path": BAD_PAGE, "old": "Body", "new": "Text"}),
    );
    call_json(
        &layout,
        "memory_patch_page",
        json!({"path": BAD_PAGE, "pinned": true}),
    );

    let after = source(&layout, BAD_PAGE);
    assert!(after.contains("target: nowhere"), "{after}");
    assert!(after.ends_with("Text.\n"), "{after}");
}

#[test]
fn patch_with_null_relations_leaves_the_frontmatter_alone() {
    let (_guard, layout) = seeded();
    page(&layout, BAD_PAGE, BAD_RELATION);

    call_json(
        &layout,
        "memory_patch_page",
        json!({"path": BAD_PAGE, "relations": null}),
    );

    assert_eq!(source(&layout, BAD_PAGE), BAD_RELATION);
}
