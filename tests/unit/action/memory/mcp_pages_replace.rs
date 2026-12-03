//! `memory_write_page` with `replace: true`.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::{Value, json};

use super::page_tests::{call_json, files, hashed, page, source};
use crate::action::memory::mcp::{MemoryCaller, call, call_as};
use crate::domain::name::FeatureName;
use crate::domain::observation::{Importance, Observation};
use crate::domain::sanitize::{SanitizeContext, Sanitized};
use crate::store::layout::Layout;
use crate::store::memory::db::MemoryDb;
use crate::store::memory::observations::insert_batch;
use crate::test_support::seeded_hall;

const REFUSED: &str = "`update` pages belong to the delivery record and cannot be replaced unless the current feature wrote it and has not been delivered";
const REFUSED_AFTER_DELIVERY: &str = "`update` pages belong to the delivery record and cannot be replaced after its feature was delivered";

fn hall() -> (tempfile::TempDir, Layout) {
    let (guard, root) = seeded_hall();
    (guard, Layout::at(root))
}

fn caller(feature: &str) -> MemoryCaller {
    MemoryCaller {
        session: Some("s1".to_owned()),
        feature: Some(FeatureName::new(feature).unwrap()),
        ..MemoryCaller::default()
    }
}

fn write_as(layout: &Layout, who: &MemoryCaller, args: &Value) -> Result<Value, String> {
    call_as(layout, "memory_write_page", args, who).map(|text| serde_json::from_str(&text).unwrap())
}

fn record(layout: &Layout, feature: &str, source_event: &str, body: &Value) {
    let observation = Observation {
        event_id: format!("{feature}-{source_event}"),
        source_event: source_event.to_owned(),
        occurred_at: "2026-11-05T10:00:00Z".to_owned(),
        session_id: "s1".to_owned(),
        native_session_id: String::new(),
        provider: String::new(),
        ivar_version: "0".to_owned(),
        feature: feature.to_owned(),
        parent_feature: String::new(),
        repo: String::new(),
        origin: String::new(),
        importance: Importance::memory_page_written(),
        attempt_id: String::new(),
        body: body.to_string(),
    };
    let ctx = SanitizeContext::new(layout.root().to_path_buf(), Vec::new());
    let mut db = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    insert_batch(&mut db, &[Sanitized::sanitize(observation, &ctx).unwrap()]).unwrap();
}

fn update_args(body: &str, replace: bool) -> Value {
    json!({"kind": "update", "title": "Shipped", "body": body, "replace": replace})
}

#[test]
fn replace_overwrites_the_page_and_reports_no_similar_page() {
    let (_guard, layout) = hall();
    call_json(
        &layout,
        "memory_write_page",
        json!({"kind": "gotcha", "title": "Shadow tables", "body": "v1\n"}),
    );

    let out = call_json(
        &layout,
        "memory_write_page",
        json!({"kind": "gotcha", "title": "Shadow tables", "body": "v2\n", "replace": true}),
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
        "---\ntitle: \"Shadow tables\"\n---\nv2\n"
    );
}

#[test]
fn replace_finds_a_page_numbered_past_999() {
    let (_guard, layout) = hall();
    page(&layout, "docs/memory/product/999-pricing.md", "# Pricing\n");
    page(
        &layout,
        "docs/memory/product/1000-pricing.md",
        "# Pricing\n",
    );

    let out = call_json(
        &layout,
        "memory_write_page",
        json!({"kind": "product", "title": "Pricing", "body": "v2\n", "replace": true}),
    );

    assert_eq!(out["path"], "docs/memory/product/1000-pricing.md");
}

#[test]
fn replace_on_a_product_page_overwrites_the_page_with_the_same_slug() {
    let (_guard, layout) = hall();
    let args = json!({"kind": "product", "title": "Pricing", "body": "v1\n"});
    call_json(&layout, "memory_write_page", args);
    page(&layout, "docs/memory/product/002-other.md", "# Other\n");

    let replaced = call_json(
        &layout,
        "memory_write_page",
        json!({"kind": "product", "title": "Pricing", "body": "v2\n", "replace": true}),
    );

    assert_eq!(replaced["path"], "docs/memory/product/001-pricing.md");
    assert_eq!(
        source(&layout, "docs/memory/product/001-pricing.md"),
        "---\ntitle: \"Pricing\"\n---\nv2\n"
    );
}

#[test]
fn replace_on_a_product_page_without_one_takes_the_next_number() {
    let (_guard, layout) = hall();
    page(&layout, "docs/memory/product/002-other.md", "# Other\n");

    let fresh = call_json(
        &layout,
        "memory_write_page",
        json!({"kind": "product", "title": "Billing", "replace": true}),
    );

    assert_eq!(fresh["path"], "docs/memory/product/003-billing.md");
}

#[test]
fn replace_of_an_update_without_a_feature_is_refused() {
    let (_guard, layout) = hall();
    call_json(&layout, "memory_write_page", update_args("Done.\n", false));

    let error = call(&layout, "memory_write_page", &update_args("v2\n", true)).unwrap_err();

    assert_eq!(
        error,
        "`update` pages belong to the delivery record and cannot be replaced"
    );
    assert_eq!(
        source(&layout, "docs/memory/update/001-shipped.md"),
        "---\ntitle: \"Shipped\"\n---\nDone.\n"
    );
}

#[test]
fn the_feature_replaces_its_own_undelivered_update_in_place() {
    let (_guard, layout) = hall();
    let who = caller("checkout");
    write_as(&layout, &who, &update_args("v1\n", false)).unwrap();
    page(&layout, "docs/memory/update/002-other.md", "# Other\n");

    let second = write_as(&layout, &who, &update_args("v2\n", true)).unwrap();

    assert_eq!(
        hashed(second),
        json!({
            "path": "docs/memory/update/001-shipped.md",
            "hash": "<sha256>", "indexed": true, "similar": []
        })
    );
    assert_eq!(files(&layout, "update"), ["001-shipped.md", "002-other.md"]);
    assert_eq!(
        source(&layout, "docs/memory/update/001-shipped.md"),
        "---\ntitle: \"Shipped\"\n---\nv2\n"
    );
}

#[test]
fn replace_is_allowed_after_the_checks_and_refused_once_delivery_pushed() {
    let (_guard, layout) = hall();
    let who = caller("checkout");
    write_as(&layout, &who, &update_args("v1\n", false)).unwrap();
    record(
        &layout,
        "checkout",
        "delivery.checks",
        &json!({"passed": true}),
    );
    write_as(&layout, &who, &update_args("v2\n", true)).unwrap();
    record(&layout, "checkout", "delivery.pushed", &json!({"ok": true}));

    let error = write_as(&layout, &who, &update_args("v3\n", true)).unwrap_err();

    assert_eq!(error, REFUSED_AFTER_DELIVERY);
    assert_eq!(
        source(&layout, "docs/memory/update/001-shipped.md"),
        "---\ntitle: \"Shipped\"\n---\nv2\n"
    );
}

#[test]
fn replace_is_refused_after_a_delivered_close() {
    let (_guard, layout) = hall();
    let who = caller("checkout");
    write_as(&layout, &who, &update_args("v1\n", false)).unwrap();
    record(
        &layout,
        "checkout",
        "delivery.closed",
        &json!({"outcome": "delivered"}),
    );

    let error = write_as(&layout, &who, &update_args("v2\n", true)).unwrap_err();

    assert_eq!(error, REFUSED_AFTER_DELIVERY);
}

#[test]
fn replace_is_refused_for_the_update_of_another_feature() {
    let (_guard, layout) = hall();
    write_as(&layout, &caller("checkout"), &update_args("v1\n", false)).unwrap();

    let error = write_as(&layout, &caller("billing"), &update_args("v2\n", true)).unwrap_err();

    assert_eq!(error, REFUSED);
    assert_eq!(files(&layout, "update"), ["001-shipped.md"]);
}

#[test]
fn replace_is_refused_for_an_update_no_feature_wrote() {
    let (_guard, layout) = hall();
    page(
        &layout,
        "docs/memory/update/002-hand-written.md",
        "---\ntitle: \"Hand\"\n---\nx\n",
    );

    let error = write_as(
        &layout,
        &caller("checkout"),
        &json!({"kind": "update", "title": "Hand written", "replace": true}),
    )
    .unwrap_err();

    assert_eq!(error, REFUSED);
    assert_eq!(files(&layout, "update"), ["002-hand-written.md"]);
}
