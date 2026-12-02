//! `ivar feature pull` end to end: hall A (`<tmp>/hall`) pushes, hall B
//! (`<tmp>/machine-b/hall`, cloned from the same hall remote, so every
//! absolute path differs) pulls. Refusals are asserted by `code` under
//! `--json`: exit `0` clean, `2` refused.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::Value;

use crate::common::git;
use crate::feature_remote::{
    Hall, WORKTREE, commit_work, hall_a, json, ok, out, remote_ref, start_run,
};

pub(crate) const FEATURE: &str = ".ivar/features/checkout";

/// Hall B: a clone of A's hall remote at a different absolute root, synced.
pub(crate) fn hall_b(a: &Hall) -> Utf8PathBuf {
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

pub(crate) fn read(root: &Utf8Path, rel: &str) -> String {
    std::fs::read_to_string(root.join(rel)).unwrap()
}

fn pushed_a() -> (Hall, Utf8PathBuf) {
    let a = hall_a();
    // A plain `feature create` writes no plan; the file tests need one.
    std::fs::write(a.root.join(FEATURE).join("plan.md"), "# Plan from A\n").unwrap();
    json(&a.root, &["feature", "push", "checkout"], 0);
    let b = hall_b(&a);
    (a, b)
}

#[test]
fn feature_remote_pull_recreates_a_running_feature_at_this_halls_paths() {
    let a = hall_a();
    start_run(&a.root);
    json(&a.root, &["feature", "push", "checkout"], 0);
    let b = hall_b(&a);

    let pulled = json(&b, &["feature", "pull", "checkout"], 0);

    assert_eq!(pulled["created"], true);
    assert_eq!(pulled["promoted"], serde_json::json!(["api"]));
    assert_eq!(pulled["run_resumable"], true);
    assert_eq!(
        out(&b.join(WORKTREE), &["rev-parse", "HEAD"]),
        out(&a.root.join(WORKTREE), &["rev-parse", "HEAD"])
    );
    let plan = format!("{FEATURE}/plan.md");
    assert_eq!(read(&b, &plan), read(&a.root, &plan));
    let receipt: Value =
        serde_json::from_str(&read(&b, &format!("{FEATURE}/execution/run.json"))).unwrap();
    assert!(
        receipt["plan_path"]
            .as_str()
            .unwrap()
            .starts_with(b.as_str()),
        "{receipt}"
    );
    let baseline = receipt["baseline"]["repos"]["api"]["worktree"]
        .as_str()
        .unwrap();
    assert!(baseline.starts_with(b.as_str()), "{baseline}");
    let feature: Value =
        serde_json::from_str(&read(&b, &format!("{FEATURE}/feature.json"))).unwrap();
    assert_eq!(feature["promotions"]["api"]["worktree"], "ready");
    assert!(
        !b.join(FEATURE).join("sessions").exists(),
        "sessions never travel"
    );
    assert!(!b.join(FEATURE).join(".pull-staging").exists());

    ok(&b, &["session", "start", "checkout", "--detached"]);
    json(
        &b,
        &["feature", "execute", "start", "checkout", "--resume"],
        0,
    );
}

#[test]
fn feature_remote_pull_then_an_unchanged_push_sends_nothing_and_a_keeps_pushing() {
    let a = hall_a();
    start_run(&a.root);
    let first = json(&a.root, &["feature", "push", "checkout"], 0);
    let b = hall_b(&a);
    json(&b, &["feature", "pull", "checkout"], 0);

    // B's receipt now names B's paths, yet B changed nothing.
    let again = json(&b, &["feature", "push", "checkout"], 0);
    assert_eq!(again["snapshot"], first["snapshot"]);
    assert_eq!(again["snapshot_created"], false);
    assert_eq!(again["branches"][0]["pushed"], false);
    assert_eq!(
        remote_ref(&a.remote, "refs/ivar/features/checkout").as_deref(),
        first["snapshot"].as_str()
    );

    commit_work(&a.root, "after-b.md");
    // Only the branch moved, so the snapshot stays; the push is not refused.
    let next = json(&a.root, &["feature", "push", "checkout"], 0);
    assert_eq!(next["snapshot"], first["snapshot"]);
    assert_eq!(next["branches"][0]["pushed"], true);
}

#[test]
fn feature_remote_pull_refuses_unpushed_files_and_force_discards_them() {
    let (a, b) = pushed_a();
    json(&b, &["feature", "pull", "checkout"], 0);
    let plan = format!("{FEATURE}/plan.md");
    std::fs::write(b.join(&plan), "# Edited on B, never pushed\n").unwrap();

    let refused = json(&b, &["feature", "pull", "checkout"], 2);
    assert_eq!(refused["code"], "feature.pull_local_changes");
    assert!(
        refused["what"].as_str().unwrap().contains("plan.md"),
        "{refused}"
    );
    assert_eq!(read(&b, &plan), "# Edited on B, never pushed\n");

    json(&b, &["feature", "pull", "checkout", "--force"], 0);
    assert_eq!(read(&b, &plan), read(&a.root, &plan));
}

#[test]
fn feature_remote_pull_refuses_a_local_branch_with_unpushed_commits() {
    let (_a, b) = pushed_a();
    json(&b, &["feature", "pull", "checkout"], 0);
    commit_work(&b, "b-only.md");

    let refused = json(&b, &["feature", "pull", "checkout"], 2);

    assert_eq!(refused["code"], "feature.pull_local_changes");
    assert!(
        refused["what"].as_str().unwrap().contains("api"),
        "{refused}"
    );
}

#[test]
fn feature_remote_pull_fast_forwards_a_clean_branch_that_is_behind() {
    let (a, b) = pushed_a();
    json(&b, &["feature", "pull", "checkout"], 0);
    let tip = commit_work(&a.root, "more.md");
    json(&a.root, &["feature", "push", "checkout"], 0);

    json(&b, &["feature", "pull", "checkout"], 0);

    assert_eq!(out(&b.join(WORKTREE), &["rev-parse", "HEAD"]), tip);
}

#[test]
fn feature_remote_pull_refuses_a_child_whose_parent_is_absent() {
    let a = hall_a();
    ok(
        &a.root,
        &["feature", "create", "child", "--parent", "checkout"],
    );
    json(&a.root, &["feature", "push", "child"], 0);
    let b = hall_b(&a);

    let refused = json(&b, &["feature", "pull", "child"], 2);
    assert_eq!(refused["code"], "feature.pull_parent_absent");
    assert!(
        refused["what"].as_str().unwrap().contains("checkout"),
        "{refused}"
    );
    assert!(!b.join(".ivar/features/child/feature.json").exists());

    let absent = json(&b, &["feature", "pull", "never-pushed"], 2);
    assert_eq!(absent["code"], "feature.pull_remote_absent");
}

#[test]
fn feature_remote_pull_finishes_an_interrupted_pull() {
    let (a, b) = pushed_a();
    json(&b, &["feature", "pull", "checkout"], 0);
    // What an interrupted pull leaves: staging still there, a file half moved.
    std::fs::create_dir_all(b.join(FEATURE).join(".pull-staging")).unwrap();
    let plan = format!("{FEATURE}/plan.md");
    std::fs::write(b.join(&plan), "half\n").unwrap();

    json(&b, &["feature", "pull", "checkout"], 0);

    assert_eq!(read(&b, &plan), read(&a.root, &plan));
    assert!(!b.join(FEATURE).join(".pull-staging").exists());
}

#[test]
fn feature_remote_pull_force_resets_a_branch_with_unpushed_commits_to_the_remote_tip() {
    let (a, b) = pushed_a();
    json(&b, &["feature", "pull", "checkout"], 0);
    let pushed = out(&a.root.join(WORKTREE), &["rev-parse", "HEAD"]);
    let local = commit_work(&b, "b-only.md");
    assert_ne!(local, pushed);

    json(&b, &["feature", "pull", "checkout", "--force"], 0);

    assert_eq!(out(&b.join(WORKTREE), &["rev-parse", "HEAD"]), pushed);
}

/// A rerun after an interrupted pull skips the local-change check (the
/// staging dir means this machine was already taking the remote's state),
/// so a branch with commits the remote lacks is left alone and warned.
#[test]
fn feature_remote_pull_warns_when_a_resumed_pull_finds_a_diverged_branch() {
    let (_a, b) = pushed_a();
    json(&b, &["feature", "pull", "checkout"], 0);
    let local = commit_work(&b, "b-only.md");
    std::fs::create_dir_all(b.join(FEATURE).join(".pull-staging")).unwrap();

    let warned = json(&b, &["feature", "pull", "checkout"], 1);

    assert_eq!(
        warned["warnings"][0]["code"],
        "feature.pull_branch_diverged"
    );
    assert_eq!(warned["warnings"][0]["subject"], "api");
    assert_eq!(out(&b.join(WORKTREE), &["rev-parse", "HEAD"]), local);
    assert!(!b.join(FEATURE).join(".pull-staging").exists());
}

#[test]
fn feature_remote_pull_on_a_hall_without_upstream_is_refused() {
    let (_a, b) = pushed_a();
    git(&b, &["branch", "--unset-upstream"]);

    let refused = json(&b, &["feature", "pull", "checkout"], 2);

    assert_eq!(refused["code"], "feature.remote_absent");
    assert!(!b.join(FEATURE).join("feature.json").exists());
}
