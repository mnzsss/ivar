//! A routine memory query refreshes pages indexed under older anchor rules.

use super::support::run_ok;
use crate::common::hall_root;

#[test]
fn memory_query_removes_a_version_one_plain_word_anchor_without_editing_the_page() {
    let (_guard, root) = hall_root();
    run_ok(&root, &["init"]);
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(root.join("src/lib.rs"), "pub fn title() {}\n").unwrap();
    run_ok(&root, &["graph", "index", "--path", "src"]);
    let page_path = "docs/memory/gotcha/title.md";
    let page = root.join(page_path);
    let source = "# Title convention\n\nSee `title`.\n";
    std::fs::create_dir_all(page.parent().unwrap()).unwrap();
    std::fs::write(&page, source).unwrap();
    let query = ["memory", "query", "convention"];
    run_ok(&root, &query);
    let modified = std::fs::metadata(&page).unwrap().modified().unwrap();

    // Preserve the indexed page and its fingerprint, then restore the anchor
    // and rule version left by an older binary.
    let state_path = root.join(".ivar/spool/memory/_reindex.json");
    let read_state = || -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(&state_path).unwrap()).unwrap()
    };
    let mut state = read_state();
    state["link_rules"] = 1.into();
    std::fs::write(&state_path, state.to_string()).unwrap();

    let db = rusqlite::Connection::open(root.join(".ivar/memory.db")).unwrap();
    db.execute(
        "INSERT INTO page_anchors (page_path, repo, path, symbol)
         VALUES (?1, 'hall', 'src/lib.rs', 'title')",
        [page_path],
    )
    .unwrap();
    let anchor_count = || -> i64 {
        db.query_row(
            "SELECT count(*) FROM page_anchors WHERE page_path = ?1",
            [page_path],
            |row| row.get(0),
        )
        .unwrap()
    };
    assert_eq!(anchor_count(), 1);

    run_ok(&root, &query);

    assert_eq!(anchor_count(), 0);
    assert_eq!(read_state()["link_rules"], 2);
    assert_eq!(std::fs::read_to_string(&page).unwrap(), source);
    assert_eq!(
        std::fs::metadata(&page).unwrap().modified().unwrap(),
        modified
    );
}
