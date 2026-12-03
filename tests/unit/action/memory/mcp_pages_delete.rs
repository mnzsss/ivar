//! `memory_delete_page`.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::json;

use super::page_tests::call_json;
use crate::action::memory::mcp::{MemoryCaller, call, call_as};
use crate::domain::name::FeatureName;
use crate::store::layout::Layout;
use crate::test_support::seeded_hall;

fn hall() -> (tempfile::TempDir, Layout) {
    let (guard, root) = seeded_hall();
    (guard, Layout::at(root))
}

#[test]
fn delete_removes_the_file_and_the_index_row() {
    let (_guard, layout) = hall();
    call_json(
        &layout,
        "memory_write_page",
        json!({"kind": "decision", "title": "Pick one", "body": "Use A.\n"}),
    );

    let out = call_json(
        &layout,
        "memory_delete_page",
        json!({"path": "docs/memory/decision/pick-one.md"}),
    );
    let found = call_json(&layout, "memory_query", json!({"query": "pick"}));

    assert_eq!(
        out,
        json!({"path": "docs/memory/decision/pick-one.md", "indexed": true})
    );
    assert!(
        !layout
            .root()
            .join("docs/memory/decision/pick-one.md")
            .exists()
    );
    assert_eq!(found["pages"], json!([]));
}

#[test]
fn delete_of_a_missing_page_names_it() {
    let (_guard, layout) = hall();

    let error = call(
        &layout,
        "memory_delete_page",
        &json!({"path": "docs/memory/decision/missing.md"}),
    )
    .unwrap_err();

    assert!(
        error.starts_with("could not delete `docs/memory/decision/missing.md`: "),
        "{error}"
    );
}

#[test]
fn delete_of_an_update_is_refused_and_keeps_it() {
    let (_guard, layout) = hall();
    call_json(
        &layout,
        "memory_write_page",
        json!({"kind": "update", "title": "Shipped"}),
    );

    let error = call(
        &layout,
        "memory_delete_page",
        &json!({"path": "docs/memory/update/001-shipped.md"}),
    )
    .unwrap_err();

    assert_eq!(
        error,
        "`update` pages belong to the delivery record and cannot be deleted"
    );
    assert!(
        layout
            .root()
            .join("docs/memory/update/001-shipped.md")
            .exists()
    );
}

#[test]
fn delete_of_the_update_its_own_feature_wrote_is_refused() {
    let (_guard, layout) = hall();
    let who = MemoryCaller {
        session: Some("s1".to_owned()),
        feature: Some(FeatureName::new("checkout").unwrap()),
        ..MemoryCaller::default()
    };
    call_as(
        &layout,
        "memory_write_page",
        &json!({"kind": "update", "title": "Shipped"}),
        &who,
    )
    .unwrap();

    let error = call_as(
        &layout,
        "memory_delete_page",
        &json!({"path": "docs/memory/update/001-shipped.md"}),
        &who,
    )
    .unwrap_err();

    assert_eq!(
        error,
        "`update` pages belong to the delivery record and cannot be deleted"
    );
}
