//! `preference` pages: personal and shared, and the sync a shared page starts
//! when its caller has no session.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::json;

use super::page_tests::call_json;
use crate::action::memory::mcp::{MemoryCaller, call, call_as};
use crate::store::layout::Layout;
use crate::test_support::seeded_hall;

fn hall() -> (tempfile::TempDir, Layout) {
    let (guard, root) = seeded_hall();
    (guard, Layout::at(root))
}

fn write(layout: &Layout, extra: serde_json::Value) -> serde_json::Value {
    let mut args = json!({
        "kind": "preference",
        "title": "Plan in issues",
        "body": "In planning chats, map the work into issues and do not execute.\n",
    });
    args.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    call_json(layout, "memory_write_page", args)
}

fn with_session() -> MemoryCaller {
    MemoryCaller {
        session: Some("sess-1".to_owned()),
        ..MemoryCaller::default()
    }
}

#[test]
fn a_preference_is_personal_by_default() {
    let (_guard, layout) = hall();

    let out = write(&layout, json!({}));

    assert_eq!(
        out["path"],
        ".ivar/memory-local/preference/plan-in-issues.md"
    );
    assert!(layout.root().join(out["path"].as_str().unwrap()).is_file());
    assert!(!layout.root().join("docs/memory/preference").exists());
}

#[test]
fn preference_write_receipts_distinguish_edits_from_no_ops() {
    let (_guard, layout) = hall();
    let created = write(&layout, json!({}));
    let repeated = write(&layout, json!({"replace": true}));
    assert_eq!(created["changed"], true);
    assert_eq!(repeated["changed"], false);
    assert_eq!(created["hash"], repeated["hash"]);

    let unchanged = call_json(
        &layout,
        "memory_patch_page",
        json!({"path": created["path"]}),
    );
    assert_eq!(unchanged["changed"], false);
    assert_eq!(created["hash"], unchanged["hash"]);
}

#[test]
fn a_shared_preference_goes_to_docs_memory() {
    let (_guard, layout) = hall();

    let out = write(&layout, json!({"visibility": "shared"}));

    assert_eq!(out["path"], "docs/memory/preference/plan-in-issues.md");
    assert!(!layout.root().join(".ivar/memory-local").exists());
}

#[test]
fn both_locations_are_queried_and_read() {
    let (_guard, layout) = hall();
    write(&layout, json!({}));
    write(
        &layout,
        json!({"visibility": "shared", "title": "Reply in Portuguese", "body": "Plan in Portuguese too.\n"}),
    );

    let hits = call_json(
        &layout,
        "memory_query",
        json!({"query": "plan", "kind": ["preference"]}),
    );
    let paths: Vec<&str> = hits["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| hit["path"].as_str().unwrap())
        .collect();
    assert!(
        paths.contains(&".ivar/memory-local/preference/plan-in-issues.md"),
        "{hits}"
    );
    assert!(
        paths.contains(&"docs/memory/preference/reply-in-portuguese.md"),
        "{hits}"
    );

    for path in paths {
        let page = call_json(&layout, "memory_read_page", json!({"path": path}));
        assert_eq!(page["kind"], "preference");
    }
}

#[test]
fn patch_and_delete_work_in_both_locations_without_a_session() {
    let (_guard, layout) = hall();
    for visibility in ["personal", "shared"] {
        let path = write(&layout, json!({"visibility": visibility}))["path"]
            .as_str()
            .unwrap()
            .to_owned();

        call_json(
            &layout,
            "memory_patch_page",
            json!({"path": path, "old": "do not execute", "new": "stop at the issues"}),
        );
        let page = call_json(&layout, "memory_read_page", json!({"path": path}));
        assert!(
            page["body"]
                .as_str()
                .unwrap()
                .contains("stop at the issues")
        );

        call_json(&layout, "memory_delete_page", json!({"path": path}));
        assert!(!layout.root().join(&path).exists());
    }
}

#[test]
fn another_kind_cannot_be_personal() {
    let (_guard, layout) = hall();

    let error = call(
        &layout,
        "memory_write_page",
        &json!({"kind": "gotcha", "title": "A trap", "visibility": "personal"}),
    )
    .unwrap_err();

    assert!(
        error.contains("only a `preference` page can be personal"),
        "{error}"
    );
    let error = call(
        &layout,
        "memory_write_page",
        &json!({"kind": "preference", "title": "A", "visibility": "team"}),
    )
    .unwrap_err();
    assert!(error.contains("`personal` or `shared`"), "{error}");
}

// `detach_to_log` creates the sync log before it spawns: the log is the proof
// a sync was started, with no wait.

#[test]
fn a_shared_page_without_a_session_starts_a_sync() {
    for step in ["write", "patch", "delete"] {
        let (_guard, layout) = hall();
        let path = match step {
            "write" => None,
            _ => Some(
                write(&layout, json!({"visibility": "shared"}))["path"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
            ),
        };
        // The setup write started a sync of its own; only the step counts.
        let _ = std::fs::remove_file(layout.hall_sync_log());

        match (step, path) {
            ("write", _) => {
                write(&layout, json!({"visibility": "shared"}));
            }
            ("patch", Some(path)) => {
                call(
                    &layout,
                    "memory_patch_page",
                    &json!({"path": path, "old": "do not", "new": "never"}),
                )
                .unwrap();
            }
            (_, Some(path)) => {
                call(&layout, "memory_delete_page", &json!({"path": path})).unwrap();
            }
            _ => unreachable!(),
        }

        assert!(layout.hall_sync_log().exists(), "{step} started no sync");
    }
}

#[test]
fn a_personal_page_starts_no_sync() {
    let (_guard, layout) = hall();

    let out = write(&layout, json!({}));
    let path = out["path"].as_str().unwrap();
    call(
        &layout,
        "memory_patch_page",
        &json!({"path": path, "old": "do not", "new": "never"}),
    )
    .unwrap();
    call(&layout, "memory_delete_page", &json!({"path": path})).unwrap();

    assert!(!layout.hall_sync_log().exists());
}

#[test]
fn a_session_caller_starts_no_sync() {
    let (_guard, layout) = hall();

    let out = call_as(
        &layout,
        "memory_write_page",
        &json!({"kind": "decision", "title": "Pick one"}),
        &with_session(),
    )
    .unwrap();

    assert!(out.contains("docs/memory/decision/pick-one.md"));
    assert!(!layout.hall_sync_log().exists());
}

#[test]
fn auto_commit_off_starts_no_sync() {
    let (_guard, layout) = hall();
    let manifest_path = layout.root().join("ivar.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap();
    manifest["auto_commit"] = json!(false);
    std::fs::write(&manifest_path, manifest.to_string()).unwrap();

    write(&layout, json!({"visibility": "shared"}));

    assert!(!layout.hall_sync_log().exists());
}
