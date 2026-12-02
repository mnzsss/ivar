//! `ivar hall sync` pushes feature snapshots after the hall itself, and never
//! a repo branch. Hall A comes from `feature_remote` (`api` promoted into
//! `checkout`, one unpushed commit on the feature branch). Exit `0` clean,
//! `1` when a snapshot push is refused or fails; the hall push still lands.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::Value;

use crate::common::git;
use crate::feature_remote::{Hall, commit_work, hall_a, json, ok, out, remote_ref, start_run};
use crate::hall_sync::{branch_tip, head};

const SNAPSHOT: &str = "refs/ivar/features/checkout";

fn codes(value: &Value) -> Vec<String> {
    value["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|warning| warning["code"].as_str().unwrap().to_owned())
        .collect()
}

fn edit_plan(root: &Utf8Path, text: &str) {
    std::fs::write(root.join(".ivar/features/checkout/plan.md"), text).unwrap();
}

/// Hall B: a clone of A's hall remote at another absolute root, synced.
fn hall_b(a: &Hall) -> Utf8PathBuf {
    let root = a.root.parent().unwrap().join("machine-b/hall");
    std::fs::create_dir_all(root.parent().unwrap()).unwrap();
    git(
        root.parent().unwrap(),
        &["clone", a.remote.as_str(), root.as_str()],
    );
    for (key, value) in [
        ("user.name", "ivar tests"),
        ("user.email", "tests@ivar.invalid"),
        ("commit.gpgsign", "false"),
    ] {
        git(&root, &["config", key, value]);
    }
    ok(&root, &["sync"]);
    root
}

/// `ivar feature push checkout`: the explicit first publication.
fn publish(a: &Hall) -> String {
    json(&a.root, &["feature", "push", "checkout"], 0);
    remote_ref(&a.remote, SNAPSHOT).expect("feature push published the snapshot")
}

#[test]
fn hall_sync_never_publishes_a_feature_never_pushed() {
    let a = hall_a();

    let value = json(&a.root, &["hall", "sync"], 0);

    assert!(codes(&value).is_empty(), "{value}");
    assert_eq!(
        out(
            &a.root,
            &["ls-remote", a.remote.as_str(), "refs/ivar/features/*"]
        ),
        ""
    );
}

#[test]
fn hall_sync_pushes_a_changed_snapshot_and_never_a_branch() {
    let a = hall_a();
    let first = publish(&a);
    let branch = remote_ref(&a.api, "refs/heads/checkout");
    commit_work(&a.root, "more.md");
    edit_plan(&a.root, "# Plan, edited\n");

    json(&a.root, &["hall", "sync"], 0);

    let second = remote_ref(&a.remote, SNAPSHOT).unwrap();
    assert_ne!(second, first);
    assert_eq!(out(&a.remote, &["rev-parse", &format!("{second}^")]), first);
    assert_eq!(
        remote_ref(&a.api, "refs/heads/checkout"),
        branch,
        "never a branch"
    );
}

#[test]
fn hall_sync_asks_no_remote_about_an_unchanged_feature() {
    let a = hall_a();
    publish(&a);
    let pushed = remote_ref(&a.remote, SNAPSHOT);
    // Commit and push what the setup left, so the hall itself has nothing
    // to send either.
    json(&a.root, &["hall", "sync"], 0);
    git(
        &a.root,
        &["remote", "set-url", "origin", "/nonexistent/hall.git"],
    );

    let value = json(&a.root, &["hall", "sync"], 0);

    assert!(codes(&value).is_empty(), "{value}");
    assert_eq!(remote_ref(&a.remote, SNAPSHOT), pushed);
}

#[test]
fn hall_sync_reports_a_refused_snapshot_and_still_pushes_the_hall() {
    let a = hall_a();
    publish(&a);
    // Another machine moved the snapshot: the ref now names the hall's HEAD.
    git(
        &a.root,
        &["push", "--force", "origin", &format!("HEAD:{SNAPSHOT}")],
    );
    let moved = head(&a.root);
    edit_plan(&a.root, "# Plan, edited\n");
    std::fs::write(a.root.join("page.md"), "page\n").unwrap();

    let value = json(&a.root, &["hall", "sync"], 1);

    assert_eq!(value["pushed"], true);
    assert_eq!(head(&a.root), branch_tip(&a.remote));
    assert_eq!(codes(&value), ["hall.feature_push_refused"]);
    assert_eq!(value["warnings"][0]["subject"], "checkout");
    assert_eq!(remote_ref(&a.remote, SNAPSHOT), Some(moved));
}

#[test]
fn hall_sync_with_no_upstream_pushes_no_snapshot() {
    let a = hall_a();
    let published = publish(&a);
    git(&a.root, &["branch", "--unset-upstream"]);
    edit_plan(&a.root, "# Plan, edited\n");
    std::fs::write(a.root.join("page.md"), "page\n").unwrap();

    let value = json(&a.root, &["hall", "sync"], 1);

    assert_eq!(codes(&value), ["hall.push_skipped"]);
    assert_eq!(remote_ref(&a.remote, SNAPSHOT), Some(published));
}

#[test]
fn hall_sync_after_an_unchanged_pull_pushes_nothing_and_a_keeps_pushing() {
    let a = hall_a();
    start_run(&a.root);
    json(&a.root, &["feature", "push", "checkout"], 0);
    let pushed = remote_ref(&a.remote, SNAPSHOT);
    let b = hall_b(&a);
    json(&b, &["feature", "pull", "checkout"], 0);

    // B's receipt now names B's paths, yet B changed nothing.
    let value = json(&b, &["hall", "sync"], 0);

    assert!(codes(&value).is_empty(), "{value}");
    assert_eq!(remote_ref(&a.remote, SNAPSHOT), pushed);
    commit_work(&a.root, "after-b.md");
    json(&a.root, &["feature", "push", "checkout"], 0);
}
