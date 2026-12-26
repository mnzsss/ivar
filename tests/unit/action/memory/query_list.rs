#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::time::{Duration, SystemTime};

use super::*;
use crate::store::layout::Layout;
use crate::test_support::seeded_hall;

/// Writes a page whose file was modified `age` seconds after the epoch.
fn page(layout: &Layout, rel: &str, text: &str, modified: u64) {
    let path = layout.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(modified))
        .unwrap();
}

fn input(text: &str) -> QueryInput {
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

fn ask(layout: &Layout, input: &QueryInput) -> QueryOutcome {
    let origin = QueryOrigin {
        source: "cli",
        session: None,
    };
    query_in(layout, input, &origin).unwrap().value
}

fn paths(outcome: &QueryOutcome) -> Vec<&str> {
    outcome.pages.iter().map(|hit| hit.path.as_str()).collect()
}

fn count(layout: &Layout, sql: &str) -> i64 {
    let conn = rusqlite::Connection::open(layout.memory_db().as_std_path()).unwrap();
    conn.query_row(sql, [], |row| row.get(0)).unwrap()
}

#[test]
fn the_list_is_pinned_first_then_newest_then_by_path() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(&layout, "docs/memory/gotcha/old.md", "# Old\n", 1_000);
    page(&layout, "docs/memory/gotcha/new.md", "# New\n", 3_000);
    page(&layout, "docs/memory/gotcha/b.md", "# B\n", 2_000);
    page(&layout, "docs/memory/decision/z.md", "# Z\n", 2_000);
    page(
        &layout,
        "docs/memory/gotcha/pinned.md",
        "---\npinned: true\n---\n# Pinned\n",
        500,
    );

    let outcome = ask(&layout, &input(""));

    assert_eq!(
        paths(&outcome),
        [
            "docs/memory/gotcha/pinned.md",
            "docs/memory/gotcha/new.md",
            "docs/memory/decision/z.md",
            "docs/memory/gotcha/b.md",
            "docs/memory/gotcha/old.md",
        ]
    );
}

#[test]
fn a_touched_file_moves_up_though_its_content_is_unchanged() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(&layout, "docs/memory/gotcha/a.md", "# A\n", 1_000);
    page(&layout, "docs/memory/gotcha/b.md", "# B\n", 2_000);
    let _ = ask(&layout, &input(""));

    page(&layout, "docs/memory/gotcha/a.md", "# A\n", 3_000);
    let outcome = ask(&layout, &input(""));

    assert_eq!(
        paths(&outcome),
        ["docs/memory/gotcha/a.md", "docs/memory/gotcha/b.md"]
    );
}

#[test]
fn text_without_words_lists_and_a_word_beside_a_star_searches() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(&layout, "docs/memory/gotcha/a.md", "# A\nteardown\n", 1);
    page(&layout, "docs/memory/gotcha/b.md", "# B\nother\n", 2);

    for text in ["", " \t\n", "*", "* **", "\"\"", "\"*\""] {
        let outcome = ask(&layout, &input(text));
        assert_eq!(
            paths(&outcome),
            ["docs/memory/gotcha/b.md", "docs/memory/gotcha/a.md"],
            "{text:?}"
        );
    }
    let searched = ask(&layout, &input("* teardown"));
    assert_eq!(paths(&searched), ["docs/memory/gotcha/a.md"]);
    assert!(searched.pages[0].score > 0.0);
}

#[test]
fn a_listed_page_is_unscored_and_shows_its_start_and_anchors() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let body = format!("start of the page {}", "x".repeat(400));
    page(
        &layout,
        "docs/memory/gotcha/long.md",
        &format!("# Long\n{body}\n"),
        1,
    );

    let outcome = ask(&layout, &input("*"));

    let hit = &outcome.pages[0];
    assert!(hit.score.abs() < f64::EPSILON);
    assert!(hit.sources.is_empty());
    assert!(hit.snippet.contains("start of the page"), "{}", hit.snippet);
    assert_eq!(hit.snippet.chars().count(), 160);
    assert!(hit.anchors.is_empty());
    assert!(outcome.observations.is_empty());
}

#[test]
fn the_list_respects_the_filters() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(
        &layout,
        "docs/memory/gotcha/tagged.md",
        "---\ntags: [fts]\n---\n# Tagged\n",
        1,
    );
    page(&layout, "docs/memory/preference/short.md", "# Short\n", 2);
    page(
        &layout,
        "docs/memory/gotcha/expired.md",
        "---\nexpires_at: 2000-01-01T00:00:00Z\n---\n# Expired\n",
        3,
    );
    let tagged = "docs/memory/gotcha/tagged.md";
    let short = "docs/memory/preference/short.md";
    let expired = "docs/memory/gotcha/expired.md";
    let listed = |change: &dyn Fn(&mut QueryInput)| {
        let mut wanted = input("");
        change(&mut wanted);
        let outcome = ask(&layout, &wanted);
        paths(&outcome)
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };

    assert_eq!(listed(&|_| {}), [short, tagged]);
    assert_eq!(listed(&|q| q.kinds = vec!["gotcha".into()]), [tagged]);
    assert_eq!(listed(&|q| q.tier = Some("procedural".into())), [tagged]);
    assert_eq!(listed(&|q| q.tag = Some("fts".into())), [tagged]);
    assert_eq!(
        listed(&|q| q.include_expired = true),
        [expired, short, tagged]
    );
    assert_eq!(listed(&|q| q.limit = 1), [short]);
}

#[test]
fn the_list_stops_at_the_maximum_limit() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    for n in 0..25 {
        page(
            &layout,
            &format!("docs/memory/gotcha/g{n:02}.md"),
            "# G\n",
            1,
        );
    }
    let mut wanted = input("");
    wanted.limit = 500;

    assert_eq!(ask(&layout, &wanted).pages.len(), MAX_LIMIT);
}

#[test]
fn an_empty_list_is_a_recorded_query_and_not_a_miss() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);

    let outcome = ask(&layout, &input(""));

    assert!(outcome.pages.is_empty() && outcome.observations.is_empty());
    assert_eq!(
        count(
            &layout,
            "SELECT count(*) FROM memory_usage WHERE source = 'cli' AND error = 0"
        ),
        1
    );
    assert_eq!(count(&layout, "SELECT count(*) FROM memory_misses"), 0);
}
