//! `ivar feature execute checkpoint` and `ivar feature execute pause` push
//! the feature once the receipt is written (R-WAVE-SYNC, R-PAUSE-CMD), on
//! hall A of `feature_remote.rs`. Exit `0` clean, `1` when the push warned
//! (the receipt is written either way), `2` when the verb refused.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::Utf8Path;
use serde_json::Value;

use crate::common::{git, ivar};
use crate::feature_remote::{Hall, WORKTREE, hall_a, json, out, remote_ref, start_run};

const SNAPSHOT: &str = "refs/ivar/features/checkout";
const SUMMARY: &str = "01 done; 02 pending; next: 02";

/// The Run Receipt inside the hall remote's snapshot of `checkout`.
fn remote_receipt(a: &Hall) -> Value {
    let spec = format!("{SNAPSHOT}:execution/run.json");
    let text = out(&a.root, &["--git-dir", a.remote.as_str(), "show", &spec]);
    serde_json::from_str(&text).unwrap()
}

fn local_receipt(root: &Utf8Path) -> Value {
    let path = root.join(".ivar/features/checkout/execution/run.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn last_checkpoint(receipt: &Value) -> Value {
    receipt["checkpoints"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone()
}

fn checkpoint(root: &Utf8Path, code: i32) -> Value {
    json(
        root,
        &[
            "feature",
            "execute",
            "checkpoint",
            "checkout",
            "--wave",
            "1",
            "--summary",
            "wave 1 approved",
        ],
        code,
    )
}

fn pause(root: &Utf8Path, code: i32) -> Value {
    json(
        root,
        &[
            "feature",
            "execute",
            "pause",
            "checkout",
            "--summary",
            SUMMARY,
        ],
        code,
    )
}

#[test]
fn a_wave_checkpoint_pushes_the_snapshot_and_the_branch() {
    let a = hall_a();
    start_run(&a.root);

    let recorded = checkpoint(&a.root, 0);

    assert!(recorded.get("warnings").is_none(), "{recorded}");
    let last = last_checkpoint(&remote_receipt(&a));
    assert_eq!(last["kind"], "wave");
    assert_eq!(last["wave"]["number"], 1);
    let tip = out(&a.root.join(WORKTREE), &["rev-parse", "HEAD"]);
    assert_eq!(remote_ref(&a.api, "refs/heads/checkout"), Some(tip));
}

#[test]
fn an_unreachable_remote_warns_and_keeps_the_checkpoint() {
    let a = hall_a();
    start_run(&a.root);
    let gone = a.root.parent().unwrap().join("gone.git");
    git(&a.root, &["remote", "set-url", "origin", gone.as_str()]);

    let recorded = checkpoint(&a.root, 1);

    assert_eq!(
        recorded["warnings"][0]["code"], "execute.sync_failed",
        "{recorded}"
    );
    assert_eq!(recorded["warnings"][0]["subject"], "checkout");
    assert_eq!(last_checkpoint(&local_receipt(&a.root))["kind"], "wave");
    assert_eq!(remote_ref(&a.remote, SNAPSHOT), None);
}

#[test]
fn auto_push_off_leaves_both_remotes_alone() {
    let a = hall_a();
    start_run(&a.root);
    let path = a.root.join("ivar.json");
    let mut manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest["auto_push"] = serde_json::json!(false);
    std::fs::write(&path, serde_json::to_string_pretty(&manifest).unwrap()).unwrap();

    let recorded = checkpoint(&a.root, 0);

    assert!(recorded.get("warnings").is_none(), "{recorded}");
    assert_eq!(remote_ref(&a.remote, SNAPSHOT), None);
    assert_eq!(remote_ref(&a.api, "refs/heads/checkout"), None);
}

#[test]
fn a_busy_hall_sync_lock_does_not_stop_the_checkpoint_or_its_push() {
    let a = hall_a();
    start_run(&a.root);
    let held = std::fs::File::create(a.root.join(".ivar/hall-sync.lock")).unwrap();
    held.lock().unwrap();

    checkpoint(&a.root, 0);

    assert!(remote_ref(&a.remote, SNAPSHOT).is_some());
    drop(held);
}

#[test]
fn a_hall_without_upstream_checkpoints_as_before() {
    let a = hall_a();
    start_run(&a.root);
    git(&a.root, &["branch", "--unset-upstream"]);

    let recorded = checkpoint(&a.root, 0);

    assert!(recorded.get("warnings").is_none(), "{recorded}");
    assert_eq!(remote_ref(&a.remote, SNAPSHOT), None);
}

#[test]
fn pause_blocks_the_run_pushes_it_and_resume_picks_it_up() {
    let a = hall_a();
    start_run(&a.root);

    let paused = pause(&a.root, 0);

    assert!(paused.get("warnings").is_none(), "{paused}");
    assert_eq!(paused["receipt"]["status"], "blocked");
    let last = last_checkpoint(&paused["receipt"]);
    assert_eq!(last["kind"], "paused");
    assert_eq!(last["summary"], SUMMARY);
    let remote = remote_receipt(&a);
    assert_eq!(remote["status"], "blocked");
    assert_eq!(last_checkpoint(&remote)["kind"], "paused");

    let human = ivar()
        .current_dir(&a.root)
        .env_remove("IVAR_SESSION_ID")
        .args(["feature", "execute", "status", "checkout"])
        .assert()
        .code(0);
    let text = String::from_utf8_lossy(&human.get_output().stdout).into_owned();
    assert!(text.contains(&format!("paused: {SUMMARY}")), "{text}");
    assert!(text.contains("recovery: resume with"), "{text}");

    let resumed = json(
        &a.root,
        &["feature", "execute", "start", "checkout", "--resume"],
        0,
    );
    assert_eq!(resumed["receipt"]["status"], "active");
}

#[test]
fn pause_refuses_without_an_active_run() {
    let a = hall_a();
    assert_eq!(pause(&a.root, 2)["code"], "execute.run_missing");

    start_run(&a.root);
    pause(&a.root, 0);

    assert_eq!(pause(&a.root, 2)["code"], "execute.run_wrong_state");
}
