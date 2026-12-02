use super::fixture::*;
use super::memory_review::{checkout, scope, session_tool};
use super::*;
use crate::action::memory::events::record_memory_event;
use crate::action::memory::review::{
    Confirmation, ReviewState, confirm_in, review_in, review_or_confirm, review_state,
};
use crate::domain::memory_review::GapKind;
use crate::domain::observation::{SourceEvent, ToolEffect};
use serde_json::json;

fn page_written(layout: &Layout, path: &str) {
    record_memory_event(
        layout,
        &scope(),
        SourceEvent::MemoryPageWritten,
        &json!({"path": path, "kind": "gotcha", "action": "written", "sha256": "h"}),
    )
    .unwrap();
}

#[test]
fn not_required_is_refused_once_the_feature_wrote_a_page() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    let layout = Layout::at(root);
    page_written(&layout, "docs/memory/gotcha/g.md");

    let refused = confirm_in(
        &layout,
        &scope(),
        &checkout(),
        &[],
        Some("internal refactor".to_owned()),
    )
    .unwrap_err();

    assert_eq!(refused.code, "memory.review_not_required_with_pages");
    assert!(refused.what.contains("wrote 1"), "{}", refused.what);
    assert_eq!(
        review_state(&layout, &checkout()).unwrap(),
        ReviewState::Missing
    );
}

#[test]
fn a_confirmation_records_the_pages_the_feature_wrote() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    let layout = Layout::at(root);
    page_written(&layout, "docs/memory/gotcha/g.md");

    let report = confirm_in(&layout, &scope(), &checkout(), &[], None)
        .unwrap()
        .value;

    assert_eq!(report.last.unwrap().written, ["docs/memory/gotcha/g.md"]);
}

#[test]
fn a_page_written_in_a_descendant_session_counts_for_the_root_review() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    let layout = Layout::at(root.clone());
    child_of_checkout(&root, "checkout-ui");
    session_tool(
        &layout,
        "child-write",
        "checkout-ui",
        "2026-11-05T10:00:00Z",
        ToolEffect::Writes,
        json!({"tool": "Write", "input": {"file_path": format!("{root}/docs/memory/update/u.md")}, "result": ""}),
    );

    let report = review_in(&layout, &checkout()).unwrap().value;

    let written: Vec<&str> = report.written.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(written, ["docs/memory/update/u.md"]);
    assert!(
        !report.gaps.iter().any(|g| g.kind == GapKind::Update),
        "{:?}",
        report.gaps
    );
}

#[test]
fn the_cli_confirmation_records_a_review_the_delivery_gate_accepts() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    let layout = Layout::at(root.clone());
    let ctx = Ctx::new(root);

    let report = review_or_confirm(
        &ctx,
        Some("checkout".to_owned()),
        Some(Confirmation {
            verdicts: Vec::new(),
            not_required: Some("internal refactor".to_owned()),
        }),
    )
    .unwrap()
    .value;

    assert_eq!(
        report.last.unwrap().not_required.as_deref(),
        Some("internal refactor")
    );
    assert!(matches!(
        review_state(&layout, &checkout()).unwrap(),
        ReviewState::Reviewed { .. }
    ));
}

#[test]
fn the_cli_confirmation_keeps_the_checks_of_the_mcp_one() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    let layout = Layout::at(root.clone());
    page_written(&layout, "docs/memory/gotcha/g.md");

    let refused = review_or_confirm(
        &Ctx::new(root),
        Some("checkout".to_owned()),
        Some(Confirmation {
            verdicts: Vec::new(),
            not_required: Some("internal refactor".to_owned()),
        }),
    )
    .unwrap_err();

    assert_eq!(refused.code, "memory.review_not_required_with_pages");
    assert_eq!(
        review_state(&layout, &checkout()).unwrap(),
        ReviewState::Missing
    );
}

#[test]
fn without_a_confirmation_the_review_records_nothing() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    let layout = Layout::at(root.clone());

    review_or_confirm(&Ctx::new(root), Some("checkout".to_owned()), None).unwrap();

    assert_eq!(
        review_state(&layout, &checkout()).unwrap(),
        ReviewState::Missing
    );
}

fn long_page(index: usize) -> String {
    format!(
        "docs/memory/gotcha/{}-{index:03}.md",
        "long-segment-name".repeat(4)
    )
}

fn reviewed_rows(layout: &Layout) -> Vec<String> {
    let db = crate::store::memory::db::MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    let mut statement = db
        .conn()
        .prepare("SELECT body FROM observations WHERE source_event = 'memory.reviewed' ORDER BY id")
        .unwrap();
    statement
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn a_large_confirmation_keeps_every_page_and_the_gate_accepts_it() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    let layout = Layout::at(root);
    let pages: Vec<String> = (0..60).map(long_page).collect();
    for page in &pages {
        page_written(&layout, page);
    }

    let report = confirm_in(&layout, &scope(), &checkout(), &[], None)
        .unwrap()
        .value;

    let last = report.last.unwrap();
    assert!(!last.incomplete);
    let mut written = last.written.clone();
    written.sort();
    assert_eq!(written, pages);
    assert!(reviewed_rows(&layout).len() > 1);
    assert!(matches!(
        review_state(&layout, &checkout()).unwrap(),
        ReviewState::Reviewed { .. }
    ));
}

#[test]
fn a_missing_part_marks_the_record_incomplete_and_keeps_the_rest() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    let layout = Layout::at(root);
    for index in 0..60 {
        page_written(&layout, &long_page(index));
    }
    confirm_in(&layout, &scope(), &checkout(), &[], None).unwrap();
    {
        let db =
            crate::store::memory::db::MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
        let deleted = db
            .conn()
            .execute(
                "DELETE FROM observations WHERE source_event = 'memory.reviewed' AND body LIKE '%\"part\":2,%'",
                [],
            )
            .unwrap();
        assert_eq!(deleted, 1);
    }

    let report = review_in(&layout, &checkout()).unwrap().value;

    let last = report.last.unwrap();
    assert!(last.incomplete);
    assert!(!last.written.is_empty() && last.written.len() < 60);
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("part is missing"))
    );
    assert!(matches!(
        review_state(&layout, &checkout()).unwrap(),
        ReviewState::Reviewed { .. }
    ));
}

#[test]
fn a_small_confirmation_is_one_part() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    let layout = Layout::at(root);
    page_written(&layout, "docs/memory/gotcha/g.md");

    confirm_in(&layout, &scope(), &checkout(), &[], None).unwrap();

    let rows = reviewed_rows(&layout);
    assert_eq!(rows.len(), 1);
    let body: serde_json::Value = serde_json::from_str(&rows[0]).unwrap();
    assert_eq!(body["parts"], 1);
    assert_eq!(body["part"], 1);
}

#[test]
fn a_record_without_review_id_is_read_as_one_part() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    let layout = Layout::at(root);
    record_memory_event(
        &layout,
        &scope(),
        SourceEvent::MemoryReviewed,
        &json!({"heads": {"api": "abc"}, "verdicts": [], "written": ["docs/memory/gotcha/old.md"], "stale": [], "gaps": []}),
    )
    .unwrap();

    let report = review_in(&layout, &checkout()).unwrap().value;

    let last = report.last.unwrap();
    assert!(!last.incomplete);
    assert_eq!(last.written, ["docs/memory/gotcha/old.md"]);
}
