//! The page tools stay inside `docs/memory/<durable kind>/` and never follow
//! a symlink out of it.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::json;

use super::page_tests::{call_json, source};
use crate::action::memory::mcp::call;
use crate::store::layout::Layout;
use crate::test_support::seeded_hall;

fn hall() -> (tempfile::TempDir, Layout) {
    let (guard, root) = seeded_hall();
    (guard, Layout::at(root))
}

#[cfg(unix)]
#[test]
fn a_symlinked_kind_directory_is_refused_and_nothing_is_written_through_it() {
    let (_guard, layout) = hall();
    let outside = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(layout.root().join("docs/memory")).unwrap();
    std::os::unix::fs::symlink(outside.path(), layout.root().join("docs/memory/decision")).unwrap();

    let error = call(
        &layout,
        "memory_write_page",
        &json!({"kind": "decision", "title": "Escape"}),
    )
    .unwrap_err();

    assert_eq!(
        error,
        format!(
            "`{}` is a symlink",
            layout.root().join("docs/memory/decision")
        )
    );
    assert!(std::fs::read_dir(outside.path()).unwrap().next().is_none());
}

#[cfg(unix)]
#[test]
fn a_page_file_that_is_a_symlink_is_refused_for_replace() {
    let (_guard, layout) = hall();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("target.md"), "# T\n").unwrap();
    std::fs::create_dir_all(layout.root().join("docs/memory/decision")).unwrap();
    let link = layout.root().join("docs/memory/decision/linked.md");
    std::os::unix::fs::symlink(outside.path().join("target.md"), &link).unwrap();

    let error = call(
        &layout,
        "memory_write_page",
        &json!({"kind": "decision", "title": "Linked", "replace": true}),
    )
    .unwrap_err();

    assert_eq!(error, format!("`{link}` is a symlink"));
    assert_eq!(
        std::fs::read_to_string(outside.path().join("target.md")).unwrap(),
        "# T\n"
    );
}

#[cfg(unix)]
#[test]
fn patch_and_delete_refuse_a_page_file_that_is_a_symlink() {
    let (_guard, layout) = hall();
    call_json(
        &layout,
        "memory_write_page",
        json!({"kind": "decision", "title": "Pick one"}),
    );
    let outside = layout.root().join("outside.md");
    std::fs::write(&outside, "keep\n").unwrap();
    let link = layout.root().join("docs/memory/decision/linked.md");
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    let path = "docs/memory/decision/linked.md";

    let patch = call(
        &layout,
        "memory_patch_page",
        &json!({"path": path, "old": "keep", "new": "x"}),
    )
    .unwrap_err();
    let delete = call(&layout, "memory_delete_page", &json!({"path": path})).unwrap_err();

    assert_eq!(patch, format!("`{link}` is a symlink"));
    assert_eq!(delete, format!("`{link}` is a symlink"));
    assert_eq!(source(&layout, "outside.md"), "keep\n");
}

/// Each path the patch and delete tools refuse, and the answer of each.
const REFUSED: [(&str, &str, &str); 5] = [
    (
        ".ivar/memory/session/s.md",
        "a `session` page takes only `pinned` and `expires_at`; the consolidation owns its body",
        "`.ivar/memory/session/s.md` is not docs/memory/<durable kind>/<slug>.md or .ivar/memory-local/preference/<slug>.md",
    ),
    (
        "docs/memory/session/s.md",
        "`docs/memory/session/s.md` is not docs/memory/<durable kind>/<slug>.md or .ivar/memory-local/preference/<slug>.md",
        "`docs/memory/session/s.md` is not docs/memory/<durable kind>/<slug>.md or .ivar/memory-local/preference/<slug>.md",
    ),
    (
        "../x.md",
        "`../x.md` is not docs/memory/<durable kind>/<slug>.md or .ivar/memory-local/preference/<slug>.md",
        "`../x.md` is not docs/memory/<durable kind>/<slug>.md or .ivar/memory-local/preference/<slug>.md",
    ),
    (
        "/etc/passwd",
        "`/etc/passwd` is not docs/memory/<durable kind>/<slug>.md or .ivar/memory-local/preference/<slug>.md",
        "`/etc/passwd` is not docs/memory/<durable kind>/<slug>.md or .ivar/memory-local/preference/<slug>.md",
    ),
    (
        "ivar.json",
        "`ivar.json` is not docs/memory/<durable kind>/<slug>.md or .ivar/memory-local/preference/<slug>.md",
        "`ivar.json` is not docs/memory/<durable kind>/<slug>.md or .ivar/memory-local/preference/<slug>.md",
    ),
];

#[test]
fn patch_refuses_paths_outside_docs_memory_and_session_pages() {
    let (_guard, layout) = hall();

    let answers: Vec<String> = REFUSED
        .iter()
        .map(|(path, _, _)| {
            call(
                &layout,
                "memory_patch_page",
                &json!({"path": path, "old": "a", "new": "b"}),
            )
            .unwrap_err()
        })
        .collect();

    let expected: Vec<&str> = REFUSED.iter().map(|(_, patch, _)| *patch).collect();
    assert_eq!(answers, expected);
}

#[test]
fn delete_refuses_paths_outside_docs_memory_and_session_pages() {
    let (_guard, layout) = hall();

    let answers: Vec<String> = REFUSED
        .iter()
        .map(|(path, _, _)| {
            call(&layout, "memory_delete_page", &json!({"path": path})).unwrap_err()
        })
        .collect();

    let expected: Vec<&str> = REFUSED.iter().map(|(_, _, delete)| *delete).collect();
    assert_eq!(answers, expected);
}
