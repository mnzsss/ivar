#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use crate::action::Ctx;
use crate::store::layout::Layout;
use crate::test_support::seeded_hall;

pub(super) fn page(layout: &Layout, rel: &str, text: &str) {
    let path = layout.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

pub(super) fn input(text: &str) -> QueryInput {
    QueryInput {
        text: text.into(),
        kinds: vec![],
        tier: None,
        tag: None,
        limit: 10,
        include_expired: false,
        explain: true,
    }
}

#[test]
fn a_new_uncommitted_page_is_found_at_once() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    page(
        &layout,
        "docs/memory/gotcha/fts-shadow-tables.md",
        "# FTS shadow tables\n\nlist them in MEMORY_OBJECTS\n",
    );

    let outcome = query(&Ctx::new(root), &input("shadow tables"))
        .unwrap()
        .value;

    assert_eq!(
        outcome.pages[0].path,
        "docs/memory/gotcha/fts-shadow-tables.md"
    );
    assert!(outcome.observations.is_empty());
}

#[test]
fn a_query_with_the_lock_held_answers_from_the_last_good_index() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let path = "docs/memory/gotcha/teardown.md";
    page(&layout, path, "# Teardown\nabout worktree teardown\n");
    reindex::refresh(&layout).unwrap();

    let held = crate::infra::fs::lock_exclusive(&layout.memory_lock()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let outcome = query_in(
            &layout,
            &input("teardown"),
            &QueryOrigin {
                source: "cli",
                session: None,
            },
        );
        tx.send(outcome).unwrap();
    });
    let outcome = rx.recv_timeout(Duration::from_secs(2));
    drop(held);
    reader.join().unwrap();
    assert!(
        outcome.is_ok(),
        "query must answer while memory.lock is held"
    );
    assert_eq!(outcome.unwrap().unwrap().value.pages[0].path, path);
}

#[test]
fn a_linked_page_rides_along_without_matching_the_text() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    page(
        &layout,
        "docs/memory/gotcha/a.md",
        "# A\nabout teardown, see [[b]]\n",
    );
    page(
        &layout,
        "docs/memory/decision/b.md",
        "# B\nunrelated words\n",
    );

    let outcome = query(&Ctx::new(root), &input("teardown")).unwrap().value;

    let paths: Vec<_> = outcome.pages.iter().map(|h| h.path.as_str()).collect();
    assert_eq!(
        paths,
        ["docs/memory/gotcha/a.md", "docs/memory/decision/b.md"]
    );
    assert!(outcome.pages[1].sources.iter().any(|s| s.source == "links"));
}

#[test]
fn the_pinned_bonus_ranks_an_equal_match_first() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    page(
        &layout,
        "docs/memory/gotcha/plain.md",
        "# Same\nsame words here\n",
    );
    page(
        &layout,
        "docs/memory/decision/pinned.md",
        "---\npinned: true\n---\n# Same\nsame words here\n",
    );

    let outcome = query(&Ctx::new(root), &input("same words")).unwrap().value;

    assert_eq!(outcome.pages[0].path, "docs/memory/decision/pinned.md");
}

fn hit(path: &str, tier: &str, score: f64) -> QueryHit {
    QueryHit {
        path: path.into(),
        kind: String::new(),
        tier: tier.into(),
        title: String::new(),
        snippet: String::new(),
        pinned: false,
        score,
        sources: vec![],
        anchors: vec![],
    }
}

fn sorted_paths(mut hits: Vec<QueryHit>) -> Vec<String> {
    sort_hits(&mut hits);
    hits.into_iter().map(|h| h.path).collect()
}

#[test]
fn tier_breaks_an_exact_score_tie_ahead_of_the_path() {
    let paths = sorted_paths(vec![
        hit("a", "episodic", 0.5),
        hit("b", "procedural", 0.5),
        hit("c", "semantic", 0.5),
    ]);

    assert_eq!(paths, ["c", "b", "a"]);
}

#[test]
fn tier_never_outranks_a_higher_score() {
    let paths = sorted_paths(vec![
        hit("semantic", "semantic", 0.016_406),
        hit("procedure", "procedural", 0.016_407),
    ]);

    assert_eq!(paths, ["procedure", "semantic"]);
}

#[test]
fn a_semantic_page_does_not_outrank_the_procedure_the_query_names() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    page(
        &layout,
        "docs/memory/procedure/follow-up-preference.md",
        "# Follow-up preference\nHow to treat follow-ups.\n",
    );
    for f in ["a", "b", "c", "d", "e"] {
        page(
            &layout,
            &format!("docs/memory/decision/follow-ups-in-{f}.md"),
            &format!(
                "---\ntags: [follow-ups]\n---\n# Follow-ups in {f}: fixed now\nSee Follow-up preference for the rule.\n"
            ),
        );
    }

    let outcome = query(&Ctx::new(root), &input("Follow-up preference"))
        .unwrap()
        .value;

    assert_eq!(
        outcome.pages[0].path,
        "docs/memory/procedure/follow-up-preference.md"
    );
}

#[test]
fn observations_answer_only_when_no_page_matches_and_no_filter_is_set() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    page(&layout, "docs/memory/gotcha/a.md", "# A\nabout pages\n");
    {
        let db =
            crate::store::memory::db::MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
        db.conn()
            .execute(
                "INSERT INTO observations (event_id, source_event, occurred_at, native_session_id, provider, ivar_version, importance, body)
                 VALUES ('e1', 'delivery.pr', '2026-11-01T00:00:00Z', '', 'p', '0', 4, 'opened pull request 226')",
                [],
            )
            .unwrap();
    }

    let miss = query(&Ctx::new(root.clone()), &input("pull request"))
        .unwrap()
        .value;
    assert!(miss.pages.is_empty());
    assert_eq!(miss.observations[0].source_event, "delivery.pr");

    let mut filtered = input("pull request");
    filtered.kinds = vec!["gotcha".into()];
    assert!(
        query(&Ctx::new(root.clone()), &filtered)
            .unwrap()
            .value
            .observations
            .is_empty()
    );

    let hit = query(&Ctx::new(root), &input("pages")).unwrap().value;
    assert!(hit.observations.is_empty());
}

#[test]
fn the_fallback_hides_session_observations_past_retention_before_the_sweep_runs() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    {
        let db =
            crate::store::memory::db::MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
        let recent = crate::domain::session::rfc3339_now();
        for (event_id, session, occurred_at, source_event) in [
            (
                "old",
                "n-old",
                "2020-01-01T00:00:00.000000000Z",
                "session.tool",
            ),
            ("new", "n-new", recent.as_str(), "session.tool"),
            (
                "kept",
                "n-kept",
                "2020-01-01T00:00:00.000000000Z",
                "delivery.pr",
            ),
        ] {
            db.conn()
                .execute(
                    "INSERT INTO observations (event_id, source_event, occurred_at, session_id, native_session_id, provider, ivar_version, importance, body)
                     VALUES (?1, ?2, ?3, '', ?4, 'p', '0', 4, 'zebra marker')",
                    rusqlite::params![event_id, source_event, occurred_at, session],
                )
                .unwrap();
        }
    }

    let outcome = query(&Ctx::new(root), &input("zebra")).unwrap().value;

    let mut events: Vec<_> = outcome
        .observations
        .iter()
        .map(|o| (o.source_event.as_str(), o.occurred_at.starts_with("2020")))
        .collect();
    events.sort_unstable();
    assert_eq!(events, [("delivery.pr", true), ("session.tool", false)]);
}

#[test]
fn an_unknown_kind_or_tier_is_refused_and_an_oversized_limit_is_capped() {
    let (_guard, root) = seeded_hall();
    let mut bad = input("x");
    bad.kinds = vec!["rule".into()];
    assert!(query(&Ctx::new(root.clone()), &bad).is_err());
    let mut bad_tier = input("x");
    bad_tier.tier = Some("eternal".into());
    assert_eq!(
        query(&Ctx::new(root.clone()), &bad_tier).unwrap_err().code,
        "memory.tier_unknown"
    );
    let mut big = input("x");
    big.limit = 500;
    assert!(query(&Ctx::new(root.clone()), &big).is_ok());
    for n in 0..25 {
        let path = root.join(format!("docs/memory/gotcha/many-{n:02}.md"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "# Many\ncommonword\n").unwrap();
    }
    let mut many = input("commonword");
    many.limit = 500;
    assert_eq!(query(&Ctx::new(root), &many).unwrap().value.pages.len(), 20);
}

#[test]
fn an_expired_page_reached_through_a_link_stays_hidden_unless_included() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    page(
        &layout,
        "docs/memory/gotcha/a.md",
        "# A\nabout teardown, see [[b]]\n",
    );
    page(
        &layout,
        "docs/memory/decision/b.md",
        "---\nexpires_at: 2020-01-01T00:00:00Z\n---\n# B\nunrelated words\n",
    );

    let hidden = query(&Ctx::new(root.clone()), &input("teardown"))
        .unwrap()
        .value;
    let mut including = input("teardown");
    including.include_expired = true;
    let shown = query(&Ctx::new(root), &including).unwrap().value;

    let paths = |outcome: &QueryOutcome| -> Vec<String> {
        outcome.pages.iter().map(|h| h.path.clone()).collect()
    };
    assert_eq!(paths(&hidden), ["docs/memory/gotcha/a.md"]);
    assert_eq!(
        paths(&shown),
        ["docs/memory/gotcha/a.md", "docs/memory/decision/b.md"]
    );
}

#[test]
fn a_reindex_that_cannot_run_leaves_the_last_good_index_answering() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    page(
        &layout,
        "docs/memory/gotcha/teardown.md",
        "# Teardown\nabout worktree teardown\n",
    );
    query(&Ctx::new(root.clone()), &input("teardown")).unwrap();
    let lock = layout.memory_lock();
    let _ = std::fs::remove_file(&lock);
    std::fs::create_dir_all(&lock).unwrap();
    assert!(reindex::refresh(&layout).is_err());

    let outcome = query(&Ctx::new(root), &input("teardown")).unwrap().value;

    assert_eq!(outcome.pages[0].path, "docs/memory/gotcha/teardown.md");
}

#[test]
fn fts_operators_in_the_text_never_raise_a_syntax_error() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    page(&layout, "docs/memory/gotcha/x.md", "# X\nAND NEAR x\n");

    let outcome = query(&Ctx::new(root), &input("AND NEAR( * \"x"));

    assert!(outcome.is_ok());
}

#[test]
fn query_in_answers_from_a_layout_without_a_ctx() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(
        &layout,
        "docs/memory/gotcha/teardown.md",
        "# Teardown\nabout teardown\n",
    );

    let outcome = query_in(
        &layout,
        &input("teardown"),
        &QueryOrigin {
            source: "cli",
            session: None,
        },
    )
    .unwrap()
    .value;

    assert_eq!(outcome.pages[0].path, "docs/memory/gotcha/teardown.md");
}

fn seed_graph(layout: &Layout) {
    let g = crate::store::graph::db::GraphDb::open(layout.graph_db().as_std_path()).unwrap();
    g.conn()
        .execute_batch(
            "INSERT INTO repos (id, root_path, default_branch, indexed_at) VALUES ('ivar', '/i', 'main', 0);
             INSERT INTO files (id, repo, path, content_hash, mtime_ns, size_bytes, indexed_at)
               VALUES (1, 'ivar', 'src/store/quokka.rs', 'h', 0, 1, 0);",
        )
        .unwrap();
}

#[test]
fn an_anchored_page_is_found_by_its_text_and_lists_its_anchors() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    seed_graph(&layout);
    page(
        &layout,
        "docs/memory/gotcha/q.md",
        "# Q\n\nSee `src/store/quokka.rs` and `src/gone.rs`.\n",
    );

    let outcome = query(&Ctx::new(root), &input("quokka")).unwrap().value;

    let hit = &outcome.pages[0];
    assert_eq!(hit.path, "docs/memory/gotcha/q.md");
    assert!(hit.sources.iter().all(|s| s.source != "anchors"));
    assert_eq!(
        hit.anchors.len(),
        1,
        "src/gone.rs never resolved, so it is not an anchor"
    );
    assert_eq!(
        (hit.anchors[0].repo.as_str(), hit.anchors[0].path.as_str()),
        ("ivar", "src/store/quokka.rs")
    );
    assert!(!hit.anchors[0].broken);
}

#[test]
fn an_anchor_whose_file_left_the_graph_is_reported_broken_and_listed_first() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    seed_graph(&layout);
    page(
        &layout,
        "docs/memory/gotcha/q.md",
        "# Q\n\nSee `src/store/quokka.rs`.\n",
    );
    query(&Ctx::new(root.clone()), &input("quokka")).unwrap();
    let g = crate::store::graph::db::GraphDb::open(layout.graph_db().as_std_path()).unwrap();
    g.conn()
        .execute("DELETE FROM files WHERE id = 1", [])
        .unwrap();
    drop(g);

    let outcome = query(&Ctx::new(root), &input("quokka")).unwrap().value;

    assert!(outcome.pages[0].anchors[0].broken);
}

#[test]
fn a_kind_filter_leaves_the_anchors_source_out() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    seed_graph(&layout);
    page(
        &layout,
        "docs/memory/gotcha/q.md",
        "# Q\n\nSee `src/store/quokka.rs`.\n",
    );
    let mut filtered = input("quokka");
    filtered.kinds = vec!["gotcha".into()];

    let outcome = query(&Ctx::new(root), &filtered).unwrap().value;

    assert!(outcome.pages[0].sources.iter().all(|s| s.source == "fts"));
    assert_eq!(
        outcome.pages[0].anchors.len(),
        1,
        "anchors are listed even when filtered"
    );
}

pub(super) fn seed_store_files(layout: &Layout, count: usize) {
    let g = crate::store::graph::db::GraphDb::open(layout.graph_db().as_std_path()).unwrap();
    g.conn()
        .execute(
            "INSERT INTO repos (id, root_path, default_branch, indexed_at) VALUES ('ivar', '/i', 'main', 0)",
            [],
        )
        .unwrap();
    for n in 0..count {
        g.conn()
            .execute(
                "INSERT INTO files (id, repo, path, content_hash, mtime_ns, size_bytes, indexed_at)
                 VALUES (?1, 'ivar', ?2, 'h', 0, 1, 0)",
                rusqlite::params![n as i64 + 1, format!("src/store/f{n}.rs")],
            )
            .unwrap();
    }
}

#[test]
fn a_directory_segment_shared_through_anchors_does_not_beat_a_title_match() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    seed_store_files(&layout, 10);
    page(
        &layout,
        "docs/memory/gotcha/a.md",
        "# Store layout\n\nhow the store is laid out\n",
    );
    let cites: String = (0..10).map(|n| format!("`src/store/f{n}.rs` ")).collect();
    page(
        &layout,
        "docs/memory/gotcha/b.md",
        &format!("# Files\n\nSee {cites}\n"),
    );

    let outcome = query(&Ctx::new(root), &input("store")).unwrap().value;

    assert_eq!(outcome.pages[0].path, "docs/memory/gotcha/a.md");
    for hit in &outcome.pages {
        assert!(hit.sources.iter().all(|s| s.source != "anchors"));
    }
    let b = outcome
        .pages
        .iter()
        .find(|h| h.path == "docs/memory/gotcha/b.md")
        .unwrap();
    assert_eq!(b.anchors.len(), 3, "anchors are still listed");
}

#[test]
fn an_anchor_segment_alone_does_not_bring_a_page_into_the_results() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    seed_store_files(&layout, 3);
    for n in 0..3 {
        page(
            &layout,
            &format!("docs/memory/gotcha/s{n}.md"),
            &format!("# Notes {n}\n\nsee `src/store/f{n}.rs`\n"),
        );
    }
    page(
        &layout,
        "docs/memory/gotcha/quiet.md",
        "# Quiet\n\nnothing relevant\n",
    );
    query(&Ctx::new(root.clone()), &input("store")).unwrap();
    let db = crate::store::memory::db::MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    db.conn()
        .execute(
            "INSERT INTO page_anchors (page_path, repo, path, symbol)
             VALUES ('docs/memory/gotcha/quiet.md', 'ivar', 'src/store/f0.rs', NULL)",
            [],
        )
        .unwrap();
    drop(db);

    let outcome = query(&Ctx::new(root), &input("store")).unwrap().value;

    assert!(
        outcome
            .pages
            .iter()
            .take(3)
            .all(|h| h.path != "docs/memory/gotcha/quiet.md")
    );
}

#[test]
fn a_link_neighbour_never_ranks_above_an_fts_hit() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    page(
        &layout,
        "docs/memory/gotcha/seed.md",
        "# Seed\nabout teardown, see [[neighbour]]\n",
    );
    page(
        &layout,
        "docs/memory/decision/neighbour.md",
        "# Neighbour\nunrelated words\n",
    );
    for n in 0..12 {
        page(
            &layout,
            &format!("docs/memory/gotcha/t{n:02}.md"),
            &format!("# T{n:02}\n{}teardown\n", "filler ".repeat(n * 3 + 1)),
        );
    }

    let outcome = query(&Ctx::new(root), &input("teardown")).unwrap().value;

    let last_fts = outcome
        .pages
        .iter()
        .rposition(|h| h.sources.iter().any(|s| s.source == "fts"))
        .unwrap();
    let first_link_only = outcome
        .pages
        .iter()
        .position(|h| h.sources.iter().all(|s| s.source != "fts"));
    assert!(first_link_only.is_none_or(|i| i > last_fts));
}

#[test]
fn a_pinned_link_neighbour_still_trails_a_demoted_fts_hit() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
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
        "docs/memory/gotcha/late.md",
        "---\ntags: [follow-ups]\n---\n# Late\nteardown\n",
    );

    let outcome = query(&Ctx::new(root), &input("teardown")).unwrap().value;

    let paths: Vec<&str> = outcome.pages.iter().map(|h| h.path.as_str()).collect();
    assert_eq!(paths.last(), Some(&"docs/memory/decision/neighbour.md"));
}

fn usage_rows(layout: &Layout) -> Vec<(String, Option<String>, i64)> {
    let db = crate::store::memory::db::MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    let mut stmt = db
        .conn()
        .prepare("SELECT source, session, page_count FROM memory_usage ORDER BY id")
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn every_query_records_usage_and_an_empty_result_records_a_miss() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    page(&layout, "docs/memory/gotcha/a.md", "# A\nabout teardown\n");

    query_in(
        &layout,
        &input("teardown"),
        &QueryOrigin {
            source: "mcp",
            session: Some("s1".into()),
        },
    )
    .unwrap();
    query_in(
        &layout,
        &input("nothingmatches"),
        &QueryOrigin {
            source: "cli",
            session: None,
        },
    )
    .unwrap();

    assert_eq!(
        usage_rows(&layout),
        vec![
            ("mcp".to_owned(), Some("s1".to_owned()), 1),
            ("cli".to_owned(), None, 0),
        ]
    );
    let db = crate::store::memory::db::MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    let (kind, usage_id, fallback): (String, i64, i64) = db
        .conn()
        .query_row(
            "SELECT kind, usage_id, fallback FROM memory_misses",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!((kind.as_str(), usage_id, fallback), ("empty", 2, 0));
}

fn follow_ups_corpus(layout: &Layout) {
    page(
        layout,
        "docs/memory/gotcha/worktree-teardown.md",
        "# Cleanup notes\nWorktree teardown removes the directory after a long unrelated preamble: alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega.\n",
    );
    page(
        layout,
        "docs/memory/decision/follow-ups-in-sync.md",
        "---\ntags: [follow-ups]\n---\n# Follow-ups in sync: worktree teardown removes directory\nworktree teardown removes directory\n",
    );
}

#[test]
fn a_follow_ups_page_does_not_outrank_the_subject_page() {
    let (_guard, root) = seeded_hall();
    follow_ups_corpus(&Layout::at(root.clone()));

    let outcome = query(
        &Ctx::new(root),
        &input("worktree teardown removes directory"),
    )
    .unwrap()
    .value;

    assert_eq!(
        outcome.pages[0].path,
        "docs/memory/gotcha/worktree-teardown.md"
    );
}

#[test]
fn a_query_naming_follow_ups_keeps_them_first() {
    let (_guard, root) = seeded_hall();
    follow_ups_corpus(&Layout::at(root.clone()));

    let outcome = query(
        &Ctx::new(root),
        &input("follow-ups worktree teardown removes directory"),
    )
    .unwrap()
    .value;

    assert_eq!(
        outcome.pages[0].path,
        "docs/memory/decision/follow-ups-in-sync.md"
    );
}

#[test]
fn the_follow_ups_tag_filter_skips_the_prior() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    follow_ups_corpus(&layout);
    page(
        &layout,
        "docs/memory/decision/follow-ups-in-other.md",
        "---\ntags: [follow-ups]\n---\n# Follow-ups in other\nworktree\n",
    );
    let mut filtered = input("worktree teardown removes directory");
    filtered.tag = Some("follow-ups".into());

    let outcome = query(&Ctx::new(root), &filtered).unwrap().value;

    assert_eq!(
        outcome.pages[0].path,
        "docs/memory/decision/follow-ups-in-sync.md"
    );
    assert!((outcome.pages[0].score - rrf_contribution(0)).abs() < 1e-12);
}
