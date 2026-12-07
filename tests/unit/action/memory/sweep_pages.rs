#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::tests::{DAY, NOW, at, sweep};
use super::*;
use crate::store::layout::Layout;
use crate::store::memory::db::MemoryDb;

fn consolidate_if_free(
    layout: &Layout,
    now: u64,
) -> Result<crate::action::memory::consolidate::ConsolidateReport, Failure> {
    crate::test_support::until_free(
        || crate::action::memory::consolidate::consolidate_if_free(layout, now),
        |report| matches!(report, Ok(report) if report.busy),
    )
}

fn session_page(layout: &Layout, name: &str, frontmatter: &str) -> camino::Utf8PathBuf {
    let dir = layout.root().join(".ivar/memory/session");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.md"));
    std::fs::write(
        &path,
        format!("---\ntitle: \"{name}\"\n{frontmatter}---\nx\n"),
    )
    .unwrap();
    path
}

fn mark(layout: &Layout, name: &str, days_ago: u64) {
    let mut state = crate::action::memory::consolidate::state::read_state(layout);
    state.markers.insert(
        name.to_owned(),
        crate::action::memory::consolidate::state::Marker {
            last_id: 1,
            last_at: at(days_ago),
        },
    );
    crate::action::memory::consolidate::state::write_state(layout, &state).unwrap();
}

#[test]
fn session_pages_past_thirty_days_are_removed_unless_pinned() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root);
    let old = session_page(&layout, "old", "");
    let pinned = session_page(&layout, "pinned", "pinned: true\n");
    let fresh = session_page(&layout, "fresh", "");
    mark(&layout, "old", 31);
    mark(&layout, "pinned", 31);
    mark(&layout, "fresh", 2);
    crate::action::memory::reindex::refresh(&layout).unwrap();

    let report = sweep(&layout, NOW).unwrap();

    assert_eq!(report.pages_removed, 1);
    assert!(!old.exists());
    assert!(pinned.exists());
    assert!(fresh.exists());
    assert!(
        crate::action::memory::consolidate::state::read_state(&layout)
            .markers
            .contains_key("old")
    );
    let db = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    let indexed: i64 = db
        .conn()
        .query_row(
            "SELECT count(*) FROM pages WHERE path = '.ivar/memory/session/old.md'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(indexed, 0);
}

#[test]
fn an_explicit_expires_at_wins_over_pinned() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root);
    let page = session_page(
        &layout,
        "gone",
        "pinned: true\nexpires_at: \"2020-01-01T00:00:00Z\"\n",
    );
    mark(&layout, "gone", 1);
    sweep(&layout, NOW).unwrap();
    assert!(!page.exists());
}

#[test]
fn a_page_without_a_marker_ages_by_its_mtime() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root);
    let page = session_page(&layout, "nomark", "");
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(NOW - 40 * DAY);
    std::fs::File::options()
        .write(true)
        .open(&page)
        .unwrap()
        .set_modified(old)
        .unwrap();
    sweep(&layout, NOW).unwrap();
    assert!(!page.exists());
}

#[test]
fn a_page_with_broken_frontmatter_is_left_alone() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root);
    let dir = layout.root().join(".ivar/memory/session");
    std::fs::create_dir_all(&dir).unwrap();
    let page = dir.join("broken.md");
    std::fs::write(&page, "---\npinned: [unclosed\n---\nx\n").unwrap();
    mark(&layout, "broken", 31);
    sweep(&layout, NOW).unwrap();
    assert!(page.exists());
}

#[test]
fn a_page_expired_by_its_expires_at_comes_back_only_with_a_new_observation() {
    use crate::action::memory::page_file::page_rel;
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root);
    let db = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    for (id, event, importance, body) in [
        ("p", "session.prompted", 5, "fechar"),
        ("q", "session.ended", 1, "{}"),
    ] {
        db.conn()
            .execute(
                "INSERT INTO observations (event_id, source_event, occurred_at, session_id,
                    native_session_id, provider, ivar_version, origin, importance, body)
                 VALUES (?1, ?2, ?3, 's1', 'done', 'claude-code', '0', 'user', ?4, ?5)",
                rusqlite::params![id, event, at(1), importance, body],
            )
            .unwrap();
    }
    drop(db);
    let rel = page_rel("done");
    let page = layout.root().join(&rel);
    consolidate_if_free(&layout, NOW).unwrap();
    assert!(page.exists());
    crate::action::memory::mcp::call(
        &layout,
        "memory_patch_page",
        &serde_json::json!({ "path": rel, "expires_at": "2027-01-15T07:00:00Z" }),
    )
    .unwrap();

    assert_eq!(sweep(&layout, NOW).unwrap().pages_removed, 1);
    consolidate_if_free(&layout, NOW).unwrap();

    assert!(!page.exists());

    let db = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    for (id, event, importance, body) in [
        ("r", "session.prompted", 5, "voltar"),
        ("s", "session.ended", 1, "{}"),
    ] {
        db.conn()
            .execute(
                "INSERT INTO observations (event_id, source_event, occurred_at, session_id,
                    native_session_id, provider, ivar_version, origin, importance, body)
                 VALUES (?1, ?2, ?3, 's1', 'done', 'claude-code', '0', 'user', ?4, ?5)",
                rusqlite::params![id, event, at(0), importance, body],
            )
            .unwrap();
    }
    drop(db);
    consolidate_if_free(&layout, NOW).unwrap();

    let recreated = std::fs::read_to_string(&page).expect("a new observation recreates the page");
    assert!(recreated.contains("voltar"), "{recreated}");
    assert!(!recreated.contains("expires_at"), "{recreated}");
}
