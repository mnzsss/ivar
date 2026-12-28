use super::fixture::*;
use super::memory_review::{checkout, scope};
use super::*;
use crate::action::memory::review::{ReviewState, confirm_in, review_in, review_state};
use crate::domain::memory_review::{StalePage, Verdict};
use crate::store::memory::db::MemoryDb;

const UPDATE: &str = "docs/memory/update/001-shipped.md";
const FOLLOW_UPS: &str = "docs/memory/decision/next.md";
const DECISION: &str = "docs/memory/decision/rule.md";
const GOTCHA: &str = "docs/memory/gotcha/trap.md";

/// A hall whose diff changes `README.md`, with the four pages anchored to it.
fn hall_with_records() -> (impl Drop, Layout) {
    let (guard, root) = hall_with_promoted(&["api"]);
    let layout = Layout::at(root);
    std::fs::write(
        layout
            .repo_worktree(
                &RepoName::new("api").unwrap(),
                &BranchName::new("checkout").unwrap(),
            )
            .join("README.md"),
        "changed\n",
    )
    .unwrap();
    let db = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    for (page, kind, tags) in [
        (UPDATE, "update", "[]"),
        (FOLLOW_UPS, "decision", r#"["follow-ups"]"#),
        (DECISION, "decision", r#"["storage"]"#),
        (GOTCHA, "gotcha", r#"["follow-ups"]"#),
    ] {
        db.conn()
            .execute(
                "INSERT INTO pages (path, kind, tier, title, tags, size, mtime_ns, content_hash, indexed_at)
                 VALUES (?1, ?2, 'semantic', 'A', ?3, 1, 1, 'h', 't')",
                [page, kind, tags],
            )
            .unwrap();
        db.conn()
            .execute(
                "INSERT INTO page_anchors (page_path, repo, path, symbol) VALUES (?1, 'api', 'README.md', NULL)",
                [page],
            )
            .unwrap();
    }
    drop(db);
    (guard, layout)
}

fn paths(pages: &[StalePage]) -> Vec<&str> {
    pages.iter().map(|page| page.path.as_str()).collect()
}

#[test]
fn the_review_asks_no_verdict_on_the_records_of_a_past_delivery() {
    let (_guard, layout) = hall_with_records();

    let report = review_in(&layout, &checkout()).unwrap().value;

    assert_eq!(paths(&report.stale), [DECISION, GOTCHA]);
    assert!(report.preexisting_broken.is_empty());
    let verdicts = [DECISION, GOTCHA].map(|page| (page.to_owned(), Verdict::StillValid));
    confirm_in(&layout, &scope(), &checkout(), &verdicts, None).unwrap();
    assert!(matches!(
        review_state(&layout, &checkout()).unwrap(),
        ReviewState::Reviewed { .. }
    ));
}

#[test]
fn unreadable_tags_list_the_decisions_with_a_warning_that_does_not_block() {
    let (_guard, layout) = hall_with_records();
    MemoryDb::open(layout.memory_db().as_std_path())
        .unwrap()
        .conn()
        .execute("UPDATE pages SET tags = '[' WHERE kind = 'decision'", [])
        .unwrap();

    let report = review_in(&layout, &checkout()).unwrap().value;

    assert_eq!(paths(&report.stale), [FOLLOW_UPS, DECISION, GOTCHA]);
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("page tags could not be read")),
        "{:?}",
        report.warnings
    );
    let verdicts =
        [FOLLOW_UPS, DECISION, GOTCHA].map(|page| (page.to_owned(), Verdict::StillValid));
    confirm_in(&layout, &scope(), &checkout(), &verdicts, None).unwrap();
}
