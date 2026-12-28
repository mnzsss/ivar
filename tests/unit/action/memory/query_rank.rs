#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use crate::store::layout::Layout;
use crate::test_support::seeded_hall;

fn page(layout: &Layout, rel: &str, text: &str) {
    let path = layout.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn found(layout: &Layout, text: &str) -> Vec<QueryHit> {
    let input = QueryInput {
        text: text.into(),
        kinds: vec![],
        tier: None,
        tag: None,
        limit: MAX_LIMIT,
        include_expired: false,
        explain: true,
    };
    search(layout, &input).unwrap().value.pages
}

fn paths(hits: &[QueryHit]) -> Vec<&str> {
    hits.iter().map(|hit| hit.path.as_str()).collect()
}

fn source_names(hit: &QueryHit) -> Vec<&str> {
    hit.sources.iter().map(|s| s.source.as_str()).collect()
}

/// Twelve pages that say `teardown` among ever more words, the best one naming `late`, which
/// says it after 80 others. `mention` is how the best page names it.
fn teardown_hall(layout: &Layout, mention: &str) {
    page(
        layout,
        "docs/memory/gotcha/t00.md",
        &format!("# T00\nteardown {mention}\n"),
    );
    for n in 1..12 {
        page(
            layout,
            &format!("docs/memory/gotcha/t{n:02}.md"),
            &format!("# T{n:02}\n{}teardown\n", "filler ".repeat(n * 3)),
        );
    }
    page(
        layout,
        "docs/memory/gotcha/late.md",
        &format!("# Late\n{}teardown\n", "other ".repeat(80)),
    );
}

#[test]
fn a_link_neighbour_that_matches_the_text_keeps_its_place() {
    let late = "docs/memory/gotcha/late.md";
    let [linked, plain] = ["[[late]]", "late"].map(|mention| {
        let (_guard, root) = seeded_hall();
        let layout = Layout::at(root);
        teardown_hall(&layout, mention);
        found(&layout, "teardown")
    });

    assert_eq!(paths(&linked).iter().position(|p| *p == late), Some(12));
    assert_eq!(paths(&linked), paths(&plain));
    for (with, without) in linked.iter().zip(&plain) {
        assert!((with.score - without.score).abs() < 1e-12, "{}", with.path);
        assert_eq!(source_names(with), ["fts"], "{}", with.path);
    }
}

#[test]
fn a_neighbour_the_text_missed_trails_durable_and_session_hits() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(
        &layout,
        "docs/memory/gotcha/seed.md",
        "# Seed\nabout teardown, see [[neighbour]]\n",
    );
    page(
        &layout,
        "docs/memory/decision/neighbour.md",
        "---\npinned: true\n---\n# Neighbour\nunrelated words\n",
    );
    page(
        &layout,
        ".ivar/memory/session/s1.md",
        "# Session\nteardown\n",
    );

    let hits = found(&layout, "teardown");

    assert_eq!(
        paths(&hits),
        [
            "docs/memory/gotcha/seed.md",
            ".ivar/memory/session/s1.md",
            "docs/memory/decision/neighbour.md",
        ]
    );
    assert_eq!(source_names(&hits[2]), ["links"]);
}

#[test]
fn a_pinned_session_titled_with_the_word_trails_a_gotcha_that_only_mentions_it() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(
        &layout,
        ".ivar/memory/session/s1.md",
        "---\npinned: true\n---\n# Teardown\nteardown teardown\n",
    );
    page(
        &layout,
        "docs/memory/gotcha/mention.md",
        &format!("# Notes\n{}teardown\n", "filler ".repeat(60)),
    );

    let hits = found(&layout, "teardown");

    assert_eq!(
        paths(&hits),
        [
            "docs/memory/gotcha/mention.md",
            ".ivar/memory/session/s1.md"
        ]
    );
    assert!(
        hits[1].score > hits[0].score,
        "the group decides, not the score"
    );
}

#[test]
fn a_word_in_a_tag_weighs_as_one_in_the_body() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(
        &layout,
        "docs/memory/gotcha/a.md",
        "# Same\nteardown words\n",
    );
    page(
        &layout,
        "docs/memory/gotcha/b.md",
        "---\ntags: [teardown]\n---\n# Same\nwords\n",
    );
    reindex::refresh(&layout).unwrap();
    let db = open_db(&layout).unwrap();
    let filter = PageFilter {
        kinds: vec![],
        tier: None,
        tag: None,
        include_expired: false,
        now: rfc3339_now(),
    };

    let hits = pages::search_pages(db.conn(), "\"teardown\"", &filter, CANDIDATES).unwrap();

    assert_eq!(hits.len(), 2);
    assert!((hits[0].fts_rank - hits[1].fts_rank).abs() < 1e-12);
}

#[test]
fn inflections_of_a_word_find_a_page_that_says_another() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let reviewed = "docs/memory/gotcha/a.md";
    page(&layout, reviewed, "# A\nthe change was reviewed\n");

    for word in ["review", "reviews", "reviewing"] {
        assert_eq!(paths(&found(&layout, word)), [reviewed], "{word}");
    }
}

#[test]
fn session_matches_never_crowd_a_durable_match_out_of_the_candidates() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    for n in 0..CANDIDATES {
        page(
            &layout,
            &format!(".ivar/memory/session/s{n:02}.md"),
            "# Teardown\nteardown teardown\n",
        );
    }
    let durable = "docs/memory/gotcha/mention.md";
    page(
        &layout,
        durable,
        &format!("# Notes\n{}teardown\n", "filler ".repeat(60)),
    );

    let hits = found(&layout, "teardown");

    assert_eq!(hits[0].path, durable);
    assert_eq!(source_names(&hits[0]), ["fts"]);
    assert_eq!(hits.len(), MAX_LIMIT);
}
