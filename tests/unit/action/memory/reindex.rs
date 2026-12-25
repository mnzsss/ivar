#![allow(clippy::unwrap_used)]

use super::*;
use crate::store::layout::Layout;
use crate::store::memory::db::MemoryDb;
use crate::test_support::seeded_hall;

/// A report that changed nothing and found nothing: what a lock that looks busy returns.
fn is_untouched(report: &Result<ReindexReport, Failure>) -> bool {
    matches!(report, Ok(r) if (r.indexed, r.unchanged, r.removed, r.anchored) == (0, 0, 0, 0)
        && r.invalid.is_empty())
}

fn refresh_if_free(layout: &Layout) -> Result<ReindexReport, Failure> {
    crate::test_support::until_free(|| super::refresh_if_free(layout), is_untouched)
}

pub(super) fn refresh_if_free_keeping_anchors(layout: &Layout) -> Result<ReindexReport, Failure> {
    crate::test_support::until_free(
        || super::refresh_if_free_keeping_anchors(layout),
        is_untouched,
    )
}

pub(super) fn write_page(layout: &Layout, rel: &str, text: &str) {
    let path = layout.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

pub(super) fn count(layout: &Layout, sql: &str) -> i64 {
    let db = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    db.conn().query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn an_incremental_refresh_indexes_changes_and_removals() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    write_page(&layout, "docs/memory/gotcha/a.md", "# A\nfirst\n");
    write_page(&layout, "docs/memory/update/001-b.md", "# B\n");
    write_page(&layout, "docs/memory/update/002-b.cleanup.json", "{}");
    write_page(&layout, "docs/memory/gotcha/sub/ignored.md", "# nested\n");

    let first = refresh(&layout).unwrap();
    assert_eq!((first.indexed, first.unchanged, first.removed), (2, 0, 0));
    assert_eq!(first.invalid, ["docs/memory/gotcha/sub/ignored.md"]);

    let second = refresh(&layout).unwrap();
    assert_eq!((second.indexed, second.unchanged), (0, 2));

    write_page(&layout, "docs/memory/gotcha/a.md", "# A\nsecond edit\n");
    std::fs::remove_file(layout.root().join("docs/memory/update/001-b.md")).unwrap();
    let third = refresh(&layout).unwrap();
    assert_eq!((third.indexed, third.removed), (1, 1));
    assert_eq!(count(&layout, "SELECT count(*) FROM pages"), 1);

    let again = rebuild(&layout).unwrap();
    let twice = rebuild(&layout).unwrap();
    assert_eq!(
        (again.indexed, again.removed),
        (twice.indexed, twice.removed)
    );
    assert_eq!(count(&layout, "SELECT count(*) FROM pages"), 1);
}

#[test]
fn a_full_rebuild_keeps_every_observation() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    write_page(&layout, "docs/memory/gotcha/a.md", "# A\n");
    refresh(&layout).unwrap();
    {
        let db = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
        db.conn()
            .execute(
                "INSERT INTO observations (event_id, source_event, occurred_at, native_session_id, provider, ivar_version, importance, body)
                 VALUES ('e1', 'delivery.pr', '2026-11-01T00:00:00Z', '', 'p', '0', 4, 'kept')",
                [],
            )
            .unwrap();
    }

    rebuild(&layout).unwrap();

    assert_eq!(count(&layout, "SELECT count(*) FROM observations"), 1);
    assert_eq!(count(&layout, "SELECT count(*) FROM pages"), 1);
}

#[test]
fn the_leader_variant_does_not_wait_for_the_lock() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let _held = crate::infra::fs::lock_exclusive(&layout.memory_lock()).unwrap();

    let report = refresh_if_free(&layout).unwrap();

    assert_eq!(
        (report.indexed, report.unchanged, report.removed),
        (0, 0, 0)
    );
}

#[test]
fn a_failure_is_recorded_in_the_state_file_and_a_success_clears_it() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    refresh(&layout).unwrap();
    assert!(read_state(&layout).last_reindex_at.is_some());
    assert!(read_state(&layout).last_error.is_none());

    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", layout.memory_db()));
    }
    std::fs::write(layout.memory_db(), b"not a database").unwrap();
    assert!(refresh(&layout).is_err());
    assert!(read_state(&layout).last_error.is_some());

    std::fs::remove_file(layout.memory_db()).unwrap();
    refresh(&layout).unwrap();
    assert!(read_state(&layout).last_error.is_none());
}

fn make_inserts_of_boom_pages_fail(db: &MemoryDb) {
    db.conn()
        .execute_batch(
            "CREATE TRIGGER refuse_boom BEFORE INSERT ON pages WHEN NEW.path LIKE '%boom%'
             BEGIN SELECT RAISE(ABORT, 'refused'); END;",
        )
        .unwrap();
}

#[test]
fn a_lock_failure_is_recorded_like_any_other_reindex_failure() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    std::fs::create_dir_all(layout.memory_lock()).unwrap();

    assert!(refresh(&layout).is_err());
    assert!(read_state(&layout).last_error.is_some());

    write_state(&layout, &ReindexState::default());
    assert!(refresh_if_free(&layout).is_err());
    assert!(read_state(&layout).last_error.is_some());

    write_state(&layout, &ReindexState::default());
    assert!(rebuild(&layout).is_err());
    assert!(read_state(&layout).last_error.is_some());
}

#[test]
fn a_pass_that_changes_nothing_leaves_the_state_file_alone() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    write_page(&layout, "docs/memory/gotcha/a.md", "# A\n");
    refresh(&layout).unwrap();
    let mut state = read_state(&layout);
    state.last_reindex_at = Some("2000-01-01T00:00:00Z".to_owned());
    write_state(&layout, &state);

    let idle = refresh(&layout).unwrap();

    assert_eq!((idle.indexed, idle.removed), (0, 0));
    assert_eq!(
        read_state(&layout).last_reindex_at.as_deref(),
        Some("2000-01-01T00:00:00Z")
    );

    write_page(&layout, "docs/memory/gotcha/b.md", "# B\n");
    refresh(&layout).unwrap();
    assert_ne!(
        read_state(&layout).last_reindex_at.as_deref(),
        Some("2000-01-01T00:00:00Z")
    );
}

#[test]
fn a_link_resolves_once_its_target_page_is_added_later() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    write_page(&layout, "docs/memory/gotcha/a.md", "# A\nsee [[b]]\n");
    refresh(&layout).unwrap();
    let resolved = |layout: &Layout| {
        let db = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
        db.conn()
            .query_row("SELECT to_path FROM page_links", [], |r| {
                r.get::<_, Option<String>>(0)
            })
            .unwrap()
    };
    assert_eq!(resolved(&layout), None);

    refresh(&layout).unwrap();
    assert_eq!(resolved(&layout), None);

    write_page(&layout, "docs/memory/gotcha/b.md", "# B\n");
    refresh(&layout).unwrap();
    assert_eq!(
        resolved(&layout).as_deref(),
        Some("docs/memory/gotcha/b.md")
    );
}

#[test]
fn a_failed_rebuild_keeps_the_previous_index() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    write_page(&layout, "docs/memory/gotcha/a.md", "# A\nsee [[b]]\n");
    write_page(&layout, "docs/memory/gotcha/b.md", "# B\n");
    refresh(&layout).unwrap();
    write_page(&layout, "docs/memory/gotcha/boom.md", "# Boom\n");
    let mut db = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    make_inserts_of_boom_pages_fail(&db);

    assert!(refresh_locked(&layout, &mut db, true).is_err());
    drop(db);

    assert_eq!(count(&layout, "SELECT count(*) FROM pages"), 2);
    assert_eq!(count(&layout, "SELECT count(*) FROM pages_fts"), 2);
    assert_eq!(
        count(
            &layout,
            "SELECT count(*) FROM page_links WHERE to_path IS NOT NULL"
        ),
        1
    );
    assert!(read_state(&layout).last_error.is_some());
}

#[test]
fn a_rebuild_reports_the_pages_that_no_longer_exist_as_removed() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    write_page(&layout, "docs/memory/gotcha/a.md", "# A\n");
    write_page(&layout, "docs/memory/gotcha/b.md", "# B\n");
    refresh(&layout).unwrap();
    std::fs::remove_file(layout.root().join("docs/memory/gotcha/b.md")).unwrap();

    let report = rebuild(&layout).unwrap();

    assert_eq!((report.indexed, report.removed), (1, 1));
}

#[test]
fn a_markdown_file_with_an_uppercase_extension_is_invalid_not_indexed() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    write_page(&layout, "docs/memory/gotcha/a.md", "# A\n");
    write_page(&layout, "docs/memory/gotcha/Upper.MD", "# Upper\n");

    let report = refresh(&layout).unwrap();
    assert_eq!(report.indexed, 1);
    assert_eq!(report.invalid, ["docs/memory/gotcha/Upper.MD"]);
    assert_eq!(count(&layout, "SELECT count(*) FROM pages"), 1);
}

pub(super) fn seed_graph(layout: &Layout) {
    let g = crate::store::graph::db::GraphDb::open(layout.graph_db().as_std_path()).unwrap();
    g.conn()
        .execute_batch(
            "INSERT INTO repos (id, root_path, default_branch, indexed_at) VALUES ('ivar', '/i', 'main', 0);
             INSERT INTO files (id, repo, path, content_hash, mtime_ns, size_bytes, indexed_at)
               VALUES (1, 'ivar', 'src/a.rs', 'h', 0, 1, 0);",
        )
        .unwrap();
}

#[test]
fn a_page_indexed_without_a_graph_is_pending_until_the_graph_appears() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let _ = std::fs::remove_file(layout.graph_db());
    write_page(
        &layout,
        "docs/memory/gotcha/a.md",
        "# A\n\nSee `src/a.rs`.\n",
    );

    let first = refresh(&layout).unwrap();
    assert_eq!(first.anchored, 0);
    assert_eq!(
        count(
            &layout,
            "SELECT count(*) FROM pages WHERE anchors_pending = 1"
        ),
        1
    );
    assert_eq!(count(&layout, "SELECT count(*) FROM page_anchors"), 0);

    seed_graph(&layout);
    let second = refresh(&layout).unwrap();
    assert_eq!((second.indexed, second.anchored), (0, 1));
    assert_eq!(
        count(
            &layout,
            "SELECT count(*) FROM pages WHERE anchors_pending = 1"
        ),
        0
    );
    assert_eq!(
        count(
            &layout,
            "SELECT count(*) FROM page_anchors WHERE repo = 'ivar' AND path = 'src/a.rs'"
        ),
        1
    );
}

#[test]
fn editing_a_page_while_the_graph_is_missing_keeps_its_anchors_and_marks_it_pending() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    seed_graph(&layout);
    write_page(
        &layout,
        "docs/memory/gotcha/a.md",
        "# A\n\nSee `src/a.rs`.\n",
    );
    refresh(&layout).unwrap();
    std::fs::remove_file(layout.graph_db()).unwrap();

    write_page(
        &layout,
        "docs/memory/gotcha/a.md",
        "# A\n\nSee `src/a.rs` again.\n",
    );
    let report = refresh(&layout).unwrap();

    assert_eq!((report.indexed, report.anchored), (1, 0));
    assert_eq!(count(&layout, "SELECT count(*) FROM page_anchors"), 1);
    assert_eq!(
        count(
            &layout,
            "SELECT count(*) FROM pages WHERE anchors_pending = 1"
        ),
        1
    );
}

#[test]
fn editing_a_page_reanchors_it_and_removing_it_drops_its_anchors() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    seed_graph(&layout);
    write_page(
        &layout,
        "docs/memory/gotcha/a.md",
        "# A\n\nSee `src/a.rs`.\n",
    );
    refresh(&layout).unwrap();
    assert_eq!(count(&layout, "SELECT count(*) FROM page_anchors"), 1);

    write_page(
        &layout,
        "docs/memory/gotcha/a.md",
        "# A\n\nNo citation now.\n",
    );
    refresh(&layout).unwrap();
    assert_eq!(count(&layout, "SELECT count(*) FROM page_anchors"), 0);

    write_page(
        &layout,
        "docs/memory/gotcha/a.md",
        "# A\n\nSee `src/a.rs`.\n",
    );
    refresh(&layout).unwrap();
    std::fs::remove_file(layout.root().join("docs/memory/gotcha/a.md")).unwrap();
    refresh(&layout).unwrap();
    assert_eq!(count(&layout, "SELECT count(*) FROM page_anchors"), 0);
}

#[test]
fn an_empty_graph_leaves_the_page_pending_until_it_has_files() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let _ = std::fs::remove_file(layout.graph_db());
    crate::store::graph::db::GraphDb::open(layout.graph_db().as_std_path()).unwrap();
    write_page(
        &layout,
        "docs/memory/gotcha/a.md",
        "# A\n\nSee `src/a.rs`.\n",
    );

    refresh(&layout).unwrap();
    assert_eq!(
        count(
            &layout,
            "SELECT count(*) FROM pages WHERE anchors_pending = 1"
        ),
        1
    );

    seed_graph(&layout);
    let report = refresh(&layout).unwrap();
    assert_eq!(report.anchored, 1);
    assert_eq!(count(&layout, "SELECT count(*) FROM page_anchors"), 1);
}

#[test]
fn a_full_rebuild_drops_the_anchors_of_a_page_deleted_from_disk() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    seed_graph(&layout);
    write_page(
        &layout,
        "docs/memory/gotcha/a.md",
        "# A\n\nSee `src/a.rs`.\n",
    );
    refresh(&layout).unwrap();
    assert_eq!(count(&layout, "SELECT count(*) FROM page_anchors"), 1);

    std::fs::remove_file(layout.root().join("docs/memory/gotcha/a.md")).unwrap();
    rebuild(&layout).unwrap();

    assert_eq!(count(&layout, "SELECT count(*) FROM page_anchors"), 0);
    assert_eq!(count(&layout, "SELECT count(*) FROM pages"), 0);
}

#[test]
fn the_human_report_names_the_anchored_pages() {
    let report = ReindexReport {
        indexed: 2,
        unchanged: 1,
        removed: 0,
        anchored: 3,
        invalid: Vec::new(),
        ..ReindexReport::default()
    };
    let mut human = Vec::new();

    report.write_human(&mut human).unwrap();

    assert_eq!(
        String::from_utf8(human).unwrap(),
        "Indexed 2, unchanged 1, removed 0, anchored 3\n"
    );
}

#[test]
fn a_full_rebuild_keeps_every_automation_decision() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    write_page(&layout, "docs/memory/gotcha/a.md", "# A\n");
    refresh(&layout).unwrap();
    {
        let db = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
        db.conn()
            .execute(
                "INSERT INTO automation_decisions (kind, intent, created_at, updated_at)
                 VALUES ('declined', 'changelog', 'then', 'then')",
                [],
            )
            .unwrap();
        db.conn()
            .execute(
                "INSERT INTO automation_decision_texts (decision_id, normalized) VALUES (1, 'update changelog')",
                [],
            )
            .unwrap();
    }

    rebuild(&layout).unwrap();
    refresh(&layout).unwrap();

    assert_eq!(
        count(&layout, "SELECT count(*) FROM automation_decisions"),
        1
    );
    assert_eq!(
        count(&layout, "SELECT count(*) FROM automation_decision_texts"),
        1
    );
}

pub(super) fn seed_symbol(layout: &Layout, name: &str) {
    let g = crate::store::graph::db::GraphDb::open(layout.graph_db().as_std_path()).unwrap();
    g.conn().execute("DELETE FROM symbols", []).unwrap();
    g.conn()
        .execute(
            "INSERT INTO symbols (file_id, repo, name, kind, start_line, start_col, end_line, end_col)
             VALUES (1, 'ivar', ?1, 'function', 1, 0, 1, 1)",
            [name],
        )
        .unwrap();
}

#[test]
fn an_unchanged_page_with_a_renamed_symbol_is_reanchored_and_valid_pages_stay_unchanged() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    seed_graph(&layout);
    seed_symbol(&layout, "old_name");
    write_page(
        &layout,
        "docs/memory/gotcha/a.md",
        "# A\n\nSee `src/a.rs` and `old_name` and `new_name`.\n",
    );
    write_page(
        &layout,
        "docs/memory/gotcha/b.md",
        "# B\n\nSee `src/a.rs`.\n",
    );
    refresh(&layout).unwrap();
    let symbol_anchors = "SELECT count(*) FROM page_anchors WHERE page_path = 'docs/memory/gotcha/a.md' AND symbol = ";
    assert_eq!(count(&layout, &format!("{symbol_anchors}'old_name'")), 1);

    let calm = refresh(&layout).unwrap();
    assert_eq!((calm.indexed, calm.unchanged), (0, 2));

    seed_symbol(&layout, "new_name");
    let report = refresh(&layout).unwrap();
    assert_eq!((report.indexed, report.unchanged), (1, 1));
    assert_eq!(count(&layout, &format!("{symbol_anchors}'old_name'")), 0);
    assert_eq!(count(&layout, &format!("{symbol_anchors}'new_name'")), 1);

    let after = refresh(&layout).unwrap();
    assert_eq!((after.indexed, after.unchanged), (0, 2));
}

#[test]
fn without_a_usable_graph_an_unchanged_page_is_not_reresolved() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    seed_graph(&layout);
    write_page(
        &layout,
        "docs/memory/gotcha/a.md",
        "# A\n\nSee `src/a.rs`.\n",
    );
    refresh(&layout).unwrap();
    std::fs::remove_file(layout.graph_db()).unwrap();

    let report = refresh(&layout).unwrap();

    assert_eq!(
        (report.indexed, report.unchanged, report.anchored),
        (0, 1, 0)
    );
    assert_eq!(count(&layout, "SELECT count(*) FROM page_anchors"), 1);
}

fn seed_two_pages_with_old_symbol(layout: &Layout) {
    seed_graph(layout);
    seed_symbol(layout, "old_name");
    write_page(
        layout,
        "docs/memory/gotcha/a.md",
        "# A\n\nSee `src/a.rs` and `old_name`.\n",
    );
    write_page(
        layout,
        "docs/memory/gotcha/b.md",
        "# B\n\nSee `src/a.rs`.\n",
    );
    refresh(layout).unwrap();
}

#[test]
fn keeping_anchors_leaves_a_broken_anchor_for_lint_and_a_routine_refresh_repairs_it() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    seed_two_pages_with_old_symbol(&layout);
    seed_symbol(&layout, "new_name");
    let symbol = "SELECT count(*) FROM page_anchors WHERE symbol = 'old_name'";

    let kept = refresh_if_free_keeping_anchors(&layout).unwrap();
    assert_eq!((kept.indexed, kept.unchanged), (0, 2));
    assert_eq!(count(&layout, symbol), 1);

    let routine = refresh_if_free(&layout).unwrap();
    assert_eq!((routine.indexed, routine.unchanged), (1, 1));
    assert_eq!(count(&layout, symbol), 0);
}

#[test]
fn an_anchor_that_stays_broken_is_not_reresolved_until_the_graph_changes() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    seed_two_pages_with_old_symbol(&layout);
    {
        let db = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
        db.conn()
            .execute(
                "INSERT INTO page_anchors (page_path, repo, path, symbol)
                 VALUES ('docs/memory/gotcha/b.md', 'ivar', 'src/deleted.rs', NULL)",
                [],
            )
            .unwrap();
    }

    let first = refresh(&layout).unwrap();
    assert_eq!((first.indexed, first.unchanged), (0, 2));
    let second = refresh_if_free(&layout).unwrap();
    assert_eq!((second.indexed, second.unchanged), (0, 2));
    assert_eq!(
        count(
            &layout,
            "SELECT count(*) FROM page_anchors WHERE path = 'src/deleted.rs'"
        ),
        1
    );

    seed_symbol(&layout, "other_name");
    let changed = refresh(&layout).unwrap();
    assert_eq!(changed.indexed, 2);
    assert_eq!(
        count(
            &layout,
            "SELECT count(*) FROM page_anchors WHERE path = 'src/deleted.rs'"
        ),
        0
    );
}
