//! `link_rules`: pages indexed under other link or anchor rules are read once more.

#![allow(clippy::unwrap_used)]

use super::tests::{count, refresh_if_free_keeping_anchors, seed_graph, seed_symbol, write_page};
use super::{LINK_RULES, read_state, refresh, write_state};
use crate::store::layout::Layout;
use crate::store::memory::db::MemoryDb;
use crate::test_support::seeded_hall;

const RELATED: &str =
    "---\nrelations:\n  - type: supersedes\n    target: docs/memory/gotcha/b.md\n---\n# A\n";
const RESOLVED: &str = "SELECT count(*) FROM page_links WHERE to_path = 'docs/memory/gotcha/b.md'";

/// A hall indexed by an `ivar` that did not read path targets: no link, and a
/// state file without `link_rules`.
fn indexed_before_the_upgrade() -> (tempfile::TempDir, Layout) {
    let (guard, root) = seeded_hall();
    let layout = Layout::at(root);
    write_page(&layout, "docs/memory/gotcha/a.md", RELATED);
    write_page(&layout, "docs/memory/gotcha/b.md", "# B\n");
    refresh(&layout).unwrap();
    MemoryDb::open(layout.memory_db().as_std_path())
        .unwrap()
        .conn()
        .execute("DELETE FROM page_links", [])
        .unwrap();
    forget_link_rules(&layout);
    (guard, layout)
}

fn forget_link_rules(layout: &Layout) {
    let mut state = read_state(layout);
    state.link_rules = 0;
    write_state(layout, &state);
}

#[test]
fn a_state_file_without_the_field_reads_as_zero() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let dir = layout.memory_spool_dir();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("_reindex.json"), r#"{"pages": 3}"#).unwrap();

    let state = read_state(&layout);

    assert_eq!((state.pages, state.link_rules), (3, 0));
}

#[test]
fn the_first_pass_after_an_upgrade_reads_every_page_and_the_second_none() {
    let (_guard, layout) = indexed_before_the_upgrade();

    let first = refresh(&layout).unwrap();
    assert_eq!((first.indexed, first.unchanged, first.removed), (2, 0, 0));
    assert_eq!(count(&layout, RESOLVED), 1);
    assert_eq!(read_state(&layout).link_rules, LINK_RULES);

    let second = refresh(&layout).unwrap();
    assert_eq!((second.indexed, second.unchanged), (0, 2));
    assert_eq!(count(&layout, RESOLVED), 1);
}

#[test]
fn the_upgrade_pass_still_removes_a_deleted_page() {
    let (_guard, layout) = indexed_before_the_upgrade();
    std::fs::remove_file(layout.root().join("docs/memory/gotcha/b.md")).unwrap();

    let report = refresh(&layout).unwrap();

    assert_eq!((report.indexed, report.removed), (1, 1));
}

#[test]
fn a_hall_without_pages_records_the_rules() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    refresh(&layout).unwrap();
    forget_link_rules(&layout);

    refresh(&layout).unwrap();

    assert_eq!(read_state(&layout).link_rules, LINK_RULES);
}

#[test]
fn a_pass_that_keeps_anchors_leaves_the_upgrade_to_the_next_one() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    seed_graph(&layout);
    seed_symbol(&layout, "old_name");
    write_page(
        &layout,
        "docs/memory/gotcha/a.md",
        "# A\n\nSee `src/a.rs` and `old_name`.\n",
    );
    refresh(&layout).unwrap();
    forget_link_rules(&layout);
    seed_symbol(&layout, "new_name");
    let broken = "SELECT count(*) FROM page_anchors WHERE symbol = 'old_name'";

    let kept = refresh_if_free_keeping_anchors(&layout).unwrap();
    assert_eq!((kept.indexed, kept.unchanged), (0, 1));
    assert_eq!(count(&layout, broken), 1);
    assert_eq!(read_state(&layout).link_rules, 0);

    let routine = refresh(&layout).unwrap();
    assert_eq!((routine.indexed, routine.unchanged), (1, 0));
    assert_eq!(read_state(&layout).link_rules, LINK_RULES);
}

#[test]
fn version_one_plain_word_anchors_are_removed_without_editing_pages() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    seed_graph(&layout);
    seed_symbol(&layout, "title");
    write_page(&layout, "docs/memory/gotcha/a.md", "# A\n\nSee `title`.\n");
    write_page(
        &layout,
        "docs/memory/gotcha/b.md",
        "# B\n\nSee `src/a.rs` and `title`.\n",
    );
    refresh(&layout).unwrap();
    MemoryDb::open(layout.memory_db().as_std_path())
        .unwrap()
        .conn()
        .execute(
            "INSERT INTO page_anchors (page_path, repo, path, symbol)
             VALUES ('docs/memory/gotcha/a.md', 'ivar', 'src/a.rs', 'title')",
            [],
        )
        .unwrap();
    let mut state = read_state(&layout);
    state.link_rules = 1;
    write_state(&layout, &state);
    let unsupported =
        "SELECT count(*) FROM page_anchors WHERE page_path = 'docs/memory/gotcha/a.md'";
    let supported = "SELECT count(*) FROM page_anchors WHERE page_path = 'docs/memory/gotcha/b.md'";
    assert_eq!(count(&layout, unsupported), 1);

    let upgraded = refresh(&layout).unwrap();

    assert_eq!((upgraded.indexed, upgraded.unchanged), (2, 0));
    assert_eq!(count(&layout, unsupported), 0);
    assert_eq!(count(&layout, supported), 2);
    assert_eq!(read_state(&layout).link_rules, 2);

    let next = refresh(&layout).unwrap();
    assert_eq!((next.indexed, next.unchanged, next.anchored), (0, 2, 0));
}
