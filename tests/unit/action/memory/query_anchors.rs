#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::query;
use super::tests::{input, page, seed_store_files};
use crate::action::Ctx;
use crate::store::graph::db::GraphDb;
use crate::store::layout::Layout;
use crate::test_support::seeded_hall;

#[test]
fn a_query_hit_lists_at_most_three_anchors_with_broken_ones_first() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    seed_store_files(&layout, 5);
    let cites: String = (0..5).map(|n| format!("`src/store/f{n}.rs` ")).collect();
    page(
        &layout,
        "docs/memory/gotcha/files.md",
        &format!("# Inventory\n\nSee {cites}\n"),
    );
    let ctx = Ctx::new(layout.root().to_owned());
    query(&ctx, &input("inventory")).unwrap();

    let graph = GraphDb::open(layout.graph_db().as_std_path()).unwrap();
    graph
        .conn()
        .execute("DELETE FROM files WHERE id >= 4", [])
        .unwrap();
    drop(graph);

    // Hold the refresh lock so the query reports the existing anchors against the new graph.
    let _lock = crate::infra::fs::lock_exclusive(&layout.memory_lock()).unwrap();
    let outcome = query(&ctx, &input("inventory")).unwrap().value;
    let anchors: Vec<_> = outcome.pages[0]
        .anchors
        .iter()
        .map(|a| (a.path.as_str(), a.broken))
        .collect();
    assert_eq!(
        anchors,
        [
            ("src/store/f3.rs", true),
            ("src/store/f4.rs", true),
            ("src/store/f0.rs", false),
        ]
    );
}
