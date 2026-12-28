#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::eval::{run, sample};
use crate::action::Ctx;
use crate::domain::memory_rank::fts_expression;
use crate::domain::session::rfc3339_now;
use crate::store::layout::Layout;
use crate::store::memory::db::MemoryDb;
use crate::store::memory::pages::{PageFilter, search_pages};
use crate::store::memory::usage::{QueryRecord, record_query};
use crate::test_support::seeded_hall;

const EVAL_LIMIT: usize = 3;

fn page(layout: &Layout, rel: &str, text: &str) {
    let path = layout.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn usage(layout: &Layout, source: &str, query: &str) {
    let db = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    record_query(
        db.conn(),
        &QueryRecord {
            source: source.to_owned(),
            session: None,
            query: query.to_owned(),
            filters: "{}".to_owned(),
            page_count: 1,
            observation_count: 0,
            duration_ms: 1,
            error: false,
        },
    )
    .unwrap();
}

fn count(layout: &Layout, table: &str) -> i64 {
    let db = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    db.conn()
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

fn labels(layout: &Layout, lines: &[&str]) -> std::path::PathBuf {
    let file = layout.root().join("labels.jsonl").into_std_path_buf();
    std::fs::write(&file, lines.join("\n")).unwrap();
    file
}

#[test]
fn sample_lists_distinct_non_hook_queries_with_empty_expected() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    usage(&layout, "cli", "teardown");
    usage(&layout, "mcp", "teardown");
    usage(&layout, "hook", "from a hook");
    let out = layout.root().join("sample.jsonl").into_std_path_buf();

    let outcome = sample(&Ctx::new(root), 30, 100, Some(out.clone()))
        .unwrap()
        .value;

    assert_eq!(outcome.queries.len(), 1);
    assert_eq!(outcome.queries[0].query, "teardown");
    let text = std::fs::read_to_string(out).unwrap();
    assert_eq!(text, "{\"query\":\"teardown\",\"expected\":[]}\n");
}

#[test]
fn sample_skips_list_requests_without_spending_the_limit_on_them() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    usage(&layout, "cli", "teardown");
    for text in ["", " \t\n", "*", "**", "\"\"", "\"*\""] {
        usage(&layout, "mcp", text);
    }
    usage(&layout, "cli", "* locks");
    // List requests are the newest rows, so they would fill the limit first.
    MemoryDb::open(layout.memory_db().as_std_path())
        .unwrap()
        .conn()
        .execute(
            "UPDATE memory_usage SET ts = ts - 60 WHERE query IN ('teardown', '* locks')",
            [],
        )
        .unwrap();

    let outcome = sample(&Ctx::new(root), 30, 2, None).unwrap().value;

    let queries: Vec<&str> = outcome.queries.iter().map(|l| l.query.as_str()).collect();
    assert_eq!(queries, ["* locks", "teardown"]);
}

#[test]
fn run_scores_hits_and_misses_without_recording_usage() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    page(&layout, "docs/memory/gotcha/a.md", "# A\nabout teardown\n");
    page(&layout, "docs/memory/gotcha/b.md", "# B\nabout locks\n");
    let file = labels(
        &layout,
        &[
            r#"{"query":"teardown","expected":["docs/memory/gotcha/a.md"]}"#,
            r#"{"query":"teardown","expected":["docs/memory/gotcha/b.md"]}"#,
        ],
    );

    let report = run(&Ctx::new(root), &file, EVAL_LIMIT, false).unwrap();

    assert!(report.warnings.is_empty());
    let out = report.value;
    assert_eq!(out.scored, 2);
    assert!(out.queries[0].hit);
    assert!((out.queries[0].reciprocal_rank - 1.0).abs() < f64::EPSILON);
    assert!(!out.queries[1].hit);
    assert!(out.queries[1].recall.abs() < f64::EPSILON);
    assert!((out.aggregate.hit_rate - 0.5).abs() < f64::EPSILON);
    assert_eq!(count(&layout, "memory_usage"), 0);
    assert_eq!(count(&layout, "memory_misses"), 0);
}

#[test]
fn run_ranks_the_named_page_first_despite_follow_up_pages() {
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
    let file = labels(
        &layout,
        &[
            r#"{"query":"Follow-up preference","expected":["docs/memory/procedure/follow-up-preference.md"]}"#,
        ],
    );

    let out = run(&Ctx::new(root), &file, EVAL_LIMIT, false)
        .unwrap()
        .value;

    assert!(out.queries[0].hit);
    assert!((out.queries[0].reciprocal_rank - 1.0).abs() < f64::EPSILON);
}

#[test]
fn run_skips_unlabelled_lines_and_warns_about_missing_pages() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    page(&layout, "docs/memory/gotcha/a.md", "# A\nabout teardown\n");
    let file = labels(
        &layout,
        &[
            r#"{"query":"teardown","expected":[]}"#,
            "",
            r#"{"query":"teardown","expected":["docs/memory/gotcha/a.md","docs/memory/gotcha/gone.md"]}"#,
            r#"{"query":"teardown","expected":["docs/memory/gotcha/gone.md"]}"#,
        ],
    );

    let report = run(&Ctx::new(root), &file, EVAL_LIMIT, false).unwrap();

    assert_eq!(report.warnings.len(), 1);
    let out = report.value;
    assert_eq!(out.skipped_unlabelled, 1);
    assert_eq!(out.skipped_unresolvable, 1);
    assert_eq!(out.scored, 1);
    assert_eq!(out.queries[0].missing, ["docs/memory/gotcha/gone.md"]);
    assert!((out.queries[0].recall - 1.0).abs() < f64::EPSILON);
}

#[test]
fn run_hits_the_subject_page_a_follow_ups_page_used_to_outrank() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    page(
        &layout,
        "docs/memory/gotcha/worktree-teardown.md",
        "# Cleanup notes\nWorktree teardown removes the directory after a long unrelated preamble: alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega.\n",
    );
    page(
        &layout,
        "docs/memory/decision/follow-ups-in-sync.md",
        "---\ntags: [follow-ups]\n---\n# Follow-ups in sync: worktree teardown removes directory\nworktree teardown removes directory\n",
    );
    let file = labels(
        &layout,
        &[
            r#"{"query":"worktree teardown removes directory","expected":["docs/memory/gotcha/worktree-teardown.md"]}"#,
        ],
    );

    let out = run(&Ctx::new(root), &file, EVAL_LIMIT, false)
        .unwrap()
        .value;

    assert!(out.queries[0].hit);
    assert!((out.queries[0].reciprocal_rank - 1.0).abs() < f64::EPSILON);
}

#[test]
fn run_hit_rate_is_not_below_the_fts_only_order() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    page(
        &layout,
        "docs/memory/gotcha/store-layout.md",
        "# Store layout\nhow the store is laid out\n",
    );
    page(
        &layout,
        "docs/memory/gotcha/files.md",
        "# Files\nsee `src/store/a.rs` `src/store/b.rs` `src/store/c.rs`\n",
    );
    page(
        &layout,
        "docs/memory/gotcha/teardown.md",
        "# Teardown\nworktree teardown removes the directory\n",
    );
    let cases = [
        ("store", "docs/memory/gotcha/store-layout.md"),
        ("teardown", "docs/memory/gotcha/teardown.md"),
        ("files", "docs/memory/gotcha/files.md"),
    ];
    let lines: Vec<String> = cases
        .iter()
        .map(|(q, e)| format!(r#"{{"query":"{q}","expected":["{e}"]}}"#))
        .collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let file = labels(&layout, &refs);

    let out = run(&Ctx::new(root), &file, EVAL_LIMIT, false)
        .unwrap()
        .value;

    let db = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    let filter = PageFilter {
        kinds: vec![],
        tier: None,
        tag: None,
        include_expired: false,
        now: rfc3339_now(),
    };
    let baseline = cases
        .iter()
        .filter(|(q, e)| {
            let expr = fts_expression(q).unwrap();
            search_pages(db.conn(), &expr, &filter, EVAL_LIMIT)
                .unwrap()
                .iter()
                .any(|h| h.path == *e)
        })
        .count();
    #[allow(clippy::cast_precision_loss)]
    let baseline_rate = baseline as f64 / cases.len() as f64;
    assert!(out.aggregate.hit_rate >= baseline_rate - f64::EPSILON);
}

fn snapshot(
    dir: &camino::Utf8Path,
) -> std::collections::BTreeMap<std::path::PathBuf, Option<Vec<u8>>> {
    let mut entries = std::collections::BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            entries.extend(snapshot(camino::Utf8Path::from_path(&path).unwrap()));
            entries.insert(path, None);
        } else {
            entries.insert(path.clone(), Some(std::fs::read(path).unwrap()));
        }
    }
    entries
}

#[test]
fn read_only_run_scores_the_indexed_version_without_writing() {
    use crate::error::WriteHuman as _;

    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let ctx = Ctx::new(root);
    let path = "docs/memory/gotcha/a.md";
    page(&layout, path, "# A\nabout teardown\n");
    let file = labels(
        &layout,
        &[
            r#"{"query":"teardown","expected":["docs/memory/gotcha/a.md"]}"#,
            r#"{"query":"locks","expected":["docs/memory/gotcha/a.md"]}"#,
        ],
    );
    let normal = run(&ctx, &file, EVAL_LIMIT, false).unwrap().value;
    assert!(normal.queries[0].hit);
    assert!(!normal.queries[1].hit);

    // The edited page still ranks by its indexed text, as promised in the help.
    page(&layout, path, "# A\nabout locks instead\n");
    let before = snapshot(&layout.root().join(".ivar"));
    let read_only = run(&ctx, &file, EVAL_LIMIT, true).unwrap();
    assert_eq!(snapshot(&layout.root().join(".ivar")), before);
    assert!(read_only.warnings.is_empty());

    assert_eq!(
        serde_json::to_value(&normal).unwrap(),
        serde_json::to_value(&read_only.value).unwrap()
    );
    let mut normal_text = Vec::new();
    let mut read_only_text = Vec::new();
    normal.write_human(&mut normal_text).unwrap();
    read_only.value.write_human(&mut read_only_text).unwrap();
    assert_eq!(read_only_text, normal_text);
}

#[test]
fn read_only_run_rejects_a_missing_or_old_index_without_writing() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let ctx = Ctx::new(root);
    let db = layout.memory_db();
    let file = labels(&layout, &[]);
    if db.exists() {
        std::fs::remove_file(&db).unwrap();
    }
    let failure = run(&ctx, &file, EVAL_LIMIT, true).unwrap_err();
    assert_eq!(failure.code, "memory.db_unavailable");
    assert!(!db.exists());

    crate::test_support::memory_db_at_schema_eight(&db);
    let before = snapshot(&layout.root().join(".ivar"));
    let failure = run(&ctx, &file, EVAL_LIMIT, true).unwrap_err();
    assert_eq!(failure.code, "memory.read_only_outdated");
    assert_eq!(snapshot(&layout.root().join(".ivar")), before);
}
