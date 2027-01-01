#![allow(clippy::unwrap_used)]

use super::*;
use crate::store::layout::Layout;
use crate::test_support::seeded_hall;

fn page(layout: &Layout, rel: &str, text: &str) {
    let path = layout.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn codes(layout: &Layout) -> Vec<&'static str> {
    lint_in(layout)
        .into_iter()
        .map(|issue| issue.code)
        .collect()
}

#[test]
fn a_clean_hall_has_no_issues() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(
        &layout,
        "docs/memory/decision/a.md",
        "# A\n\nsee [b](../gotcha/b.md)\n",
    );
    page(&layout, "docs/memory/gotcha/b.md", "# B\n");
    assert!(lint_in(&layout).is_empty());
}

#[test]
fn a_markdown_link_to_a_missing_page_is_an_error_but_links_outside_memory_are_ignored() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(
        &layout,
        "docs/memory/decision/a.md",
        "# A\n[gone](../gotcha/gone.md) [code](../../../src/lib.rs) [ticket](../../wayfinder/x/tickets/01.md)\n",
    );
    assert_eq!(codes(&layout), ["lint.link_broken"]);
}

#[test]
fn a_same_directory_link_to_a_missing_page_is_an_error_and_a_fenced_example_is_not() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(
        &layout,
        "docs/memory/decision/a.md",
        "# A\n[gone](gone.md) [ok](a.md)\n```\n[example](nowhere.md)\n```\n",
    );
    assert_eq!(codes(&layout), ["lint.link_broken"]);
}

#[test]
fn an_unresolved_wikilink_and_relation_are_not_reported() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(
        &layout,
        "docs/memory/decision/a.md",
        "---\nrelations:\n  - type: supersedes\n    target: decision/not-yet\n---\nsee [[stub]]\n",
    );
    assert!(lint_in(&layout).is_empty());
}

#[test]
fn an_unknown_frontmatter_field_is_an_error_here() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(
        &layout,
        "docs/memory/decision/a.md",
        "---\ntitle: A\nconfidence: high\n---\nbody\n",
    );
    assert_eq!(codes(&layout), ["lint.field_unknown"]);
}

#[test]
fn kind_frontmatter_and_placement_problems_map_to_their_codes() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(&layout, "docs/memory/mystery/a.md", "# A\n");
    page(
        &layout,
        "docs/memory/decision/b.md",
        "---\nkind: gotcha\n---\nx\n",
    );
    page(&layout, "docs/memory/decision/Bad Name.md", "# C\n");
    page(&layout, "docs/memory/update/no-number.md", "# D\n");
    let found = codes(&layout);
    for code in [
        "lint.kind_unknown",
        "lint.frontmatter_invalid",
        "lint.misplaced",
    ] {
        assert!(found.contains(&code), "{code} in {found:?}");
    }
}

#[test]
fn the_outcome_reports_errors_so_the_verb_can_exit_non_zero() {
    let clean = LintOutcome { issues: Vec::new() };
    let broken = LintOutcome {
        issues: vec![Finding::with_severity(
            Severity::Error,
            "lint.link_broken",
            "p",
            "m",
            "",
        )],
    };
    assert!(!clean.has_errors());
    assert!(broken.has_errors());
}

#[test]
fn lint_reads_the_disk_not_the_index() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(
        &layout,
        "docs/memory/decision/a.md",
        "---\ntitle: A\nconfidence: high\n---\n",
    );
    assert_eq!(codes(&layout).len(), 1);
    std::fs::remove_file(layout.root().join("docs/memory/decision/a.md")).unwrap();
    assert!(lint_in(&layout).is_empty());
}

#[test]
fn an_anchor_whose_file_left_the_graph_is_a_warning_not_an_error() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let graph = crate::store::graph::db::GraphDb::open(layout.graph_db().as_std_path()).unwrap();
    graph
        .conn()
        .execute_batch(
            "INSERT INTO repos (id, root_path, default_branch, indexed_at) VALUES ('ivar', '/i', 'main', 0);
             INSERT INTO files (id, repo, path, content_hash, mtime_ns, size_bytes, indexed_at)
               VALUES (1, 'ivar', 'src/a.rs', 'h', 0, 1, 0);",
        )
        .unwrap();
    page(
        &layout,
        "docs/memory/decision/a.md",
        "# A\n\nSee `src/a.rs`.\n",
    );
    crate::action::memory::reindex::refresh(&layout).unwrap();
    graph
        .conn()
        .execute("DELETE FROM files WHERE id = 1", [])
        .unwrap();
    drop(graph);

    let issues = lint_in(&layout);

    assert_eq!(issues.len(), 1);
    let issue = issues.first().unwrap();
    assert_eq!(issue.code, "lint.anchor_broken");
    assert_eq!(issue.severity, Severity::Warning);
    assert_eq!(issue.subject, "docs/memory/decision/a.md");
    assert!(issue.message.contains("ivar:src/a.rs"));
    assert!(issue.message.contains("ivar memory reindex"));
    let outcome = LintOutcome {
        issues: issues.clone(),
    };
    assert!(!outcome.has_errors());
}

#[test]
fn without_a_graph_the_anchor_check_is_skipped() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(
        &layout,
        "docs/memory/decision/a.md",
        "# A\n\nSee `src/a.rs`.\n",
    );
    let _ = std::fs::remove_file(layout.graph_db());
    assert!(lint_in(&layout).is_empty());
}

#[test]
fn a_failed_refresh_is_a_warning_and_not_an_error() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    crate::store::graph::db::GraphDb::open(layout.graph_db().as_std_path()).unwrap();
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", layout.memory_db()));
    }
    std::fs::write(layout.memory_db(), b"not a database").unwrap();

    let issues = lint_in(&layout);

    let issue = issues
        .iter()
        .find(|issue| issue.code == "lint.reindex_failed")
        .unwrap();
    assert_eq!(issue.severity, Severity::Warning);
    assert!(!issue.message.is_empty());
    assert!(!LintOutcome { issues }.has_errors());
}

#[test]
fn two_update_files_with_one_number_are_a_warning_not_an_error() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(&layout, "docs/memory/update/001-a.md", "# A\n");
    page(&layout, "docs/memory/update/001-b.cleanup.json", "{}");
    page(&layout, "docs/memory/update/002-c.md", "# C\n");

    let issues = lint_in(&layout);
    let duplicates: Vec<_> = issues
        .iter()
        .filter(|issue| issue.code == "lint.update_number_duplicate")
        .collect();

    assert_eq!(duplicates.len(), 1);
    assert_eq!(
        duplicates.first().map(|issue| issue.severity),
        Some(Severity::Warning)
    );
}

fn duplicate_issues(layout: &Layout) -> Vec<LintIssue> {
    lint_in(layout)
        .into_iter()
        .filter(|issue| issue.code == "lint.update_number_duplicate")
        .collect()
}

#[test]
fn a_page_and_its_cleanup_record_are_one_entry() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(&layout, "docs/memory/update/120-feature-x.md", "# X\n");
    page(
        &layout,
        "docs/memory/update/120-feature-x.cleanup.json",
        "{}",
    );

    assert!(duplicate_issues(&layout).is_empty());
}

#[test]
fn an_asset_directory_is_not_a_duplicate() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(&layout, "docs/memory/update/121-feature-y.md", "# Y\n");
    std::fs::create_dir_all(layout.root().join("docs/memory/update/121-feature-y")).unwrap();

    assert!(duplicate_issues(&layout).is_empty());
}

#[test]
fn the_duplicate_warning_has_a_fix() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(&layout, "docs/memory/update/001-a.md", "# A\n");
    page(&layout, "docs/memory/update/001-b.md", "# B\n");

    let issues = duplicate_issues(&layout);
    let fix = &issues.first().unwrap().fix.action;
    assert!(fix.contains("memory.accepted_update_numbers"), "{fix}");
    assert!(fix.contains("already committed stay as they are"), "{fix}");
}

#[test]
fn an_accepted_number_is_not_reported_but_a_new_one_is() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let manifest_path = layout.root().join("ivar.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap();
    manifest.as_object_mut().unwrap().insert(
        "memory".to_owned(),
        serde_json::json!({"accepted_update_numbers": [1]}),
    );
    std::fs::write(&manifest_path, serde_json::to_string(&manifest).unwrap()).unwrap();
    page(&layout, "docs/memory/update/001-a.md", "# A\n");
    page(&layout, "docs/memory/update/001-b.md", "# B\n");
    page(&layout, "docs/memory/update/002-c.md", "# C\n");
    page(&layout, "docs/memory/update/002-d.md", "# D\n");

    let issues = duplicate_issues(&layout);
    assert_eq!(issues.len(), 1);
    assert!(issues.first().unwrap().message.contains("002"));
}

#[test]
fn a_hand_edited_preference_gets_warnings_and_no_error() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(
        &layout,
        "docs/memory/preference/a.md",
        "---\ntitle: A\nrepos: [gone]\n---\nRule.\n",
    );
    page(
        &layout,
        ".ivar/memory-local/preference/b.md",
        "---\ntitle: B\nrequired: true\n---\nRule.\n",
    );

    let issues = lint_in(&layout);

    let mut found: Vec<_> = issues.iter().map(|i| (i.code, i.severity)).collect();
    found.sort_by_key(|(code, _)| *code);
    assert_eq!(
        found,
        [
            ("lint.repo_unknown", Severity::Warning),
            ("lint.required_personal", Severity::Warning),
        ]
    );
}
