//! `ivar feature pull` against what it must not break: the run lock of this
//! machine, a snapshot newer than this binary, and a Run Receipt whose plan
//! path names the other machine. The snapshot is rewritten in place on the
//! hall remote, as another machine's push would leave it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::os::unix::fs::MetadataExt;
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use serde_json::Value;

use crate::common::git;
use crate::feature_remote::{Hall, hall_a, json, start_run};
use crate::feature_remote_pull::{FEATURE, hall_b, read};

const REF: &str = "refs/ivar/features/checkout";

/// A running feature pushed from A and pulled once by B.
fn pulled_run() -> (Hall, Utf8PathBuf) {
    let a = hall_a();
    start_run(&a.root);
    json(&a.root, &["feature", "push", "checkout"], 0);
    let b = hall_b(&a);
    json(&b, &["feature", "pull", "checkout"], 0);
    (a, b)
}

/// Replace `rel` in the remote snapshot with `edit` of it, as a new commit.
fn rewrite_snapshot(a: &Hall, rel: &str, edit: impl Fn(String) -> String) {
    let scratch = a.root.parent().unwrap().join("scratch");
    let _ = std::fs::remove_dir_all(&scratch);
    git(
        a.root.parent().unwrap(),
        &["clone", a.remote.as_str(), scratch.as_str()],
    );
    git(&scratch, &["fetch", "origin", REF]);
    git(&scratch, &["checkout", "--detach", "FETCH_HEAD"]);
    let path = scratch.join(rel);
    std::fs::write(&path, edit(std::fs::read_to_string(&path).unwrap())).unwrap();
    git(&scratch, &["commit", "-am", "rewrite"]);
    git(
        &scratch,
        &["push", "--force", "origin", &format!("HEAD:{REF}")],
    );
}

fn lock_path(b: &Utf8PathBuf) -> Utf8PathBuf {
    b.join(FEATURE).join("execution/run.json.lock")
}

#[test]
fn pull_keeps_the_run_lock_file_of_this_machine() {
    let (a, b) = pulled_run();
    let lock = lock_path(&b);
    std::fs::write(&lock, "").unwrap();
    let inode = std::fs::metadata(&lock).unwrap().ino();
    rewrite_snapshot(&a, "plan.md", |plan| format!("{plan}\nEdited on A.\n"));

    json(&b, &["feature", "pull", "checkout"], 0);

    assert!(read(&b, &format!("{FEATURE}/plan.md")).contains("Edited on A."));
    assert_eq!(std::fs::metadata(&lock).unwrap().ino(), inode);
}

#[test]
fn pull_waits_while_the_run_lock_is_held() {
    let (a, b) = pulled_run();
    rewrite_snapshot(&a, "plan.md", |plan| format!("{plan}\nEdited on A.\n"));
    let plan = format!("{FEATURE}/plan.md");
    let before = read(&b, &plan);
    let held = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path(&b))
        .unwrap();
    held.lock().unwrap();

    let mut child = std::process::Command::new(assert_cmd::cargo::cargo_bin("ivar"))
        .current_dir(&b)
        .env("IVAR_NO_UPDATE_CHECK", "1")
        .env_remove("IVAR_FEATURE")
        .env_remove("IVAR_SESSION_ID")
        .args(["--json", "feature", "pull", "checkout"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        assert!(
            child.try_wait().unwrap().is_none(),
            "pull finished while the run lock was held"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(read(&b, &plan), before);

    drop(held);
    assert!(child.wait().unwrap().success());
    assert!(read(&b, &plan).contains("Edited on A."));
}

#[test]
fn pull_refuses_a_snapshot_newer_than_this_binary_before_moving_anything() {
    let (a, b) = pulled_run();
    rewrite_snapshot(&a, "feature.json", |text| {
        let mut feature: Value = serde_json::from_str(&text).unwrap();
        feature["version"] = 99.into();
        serde_json::to_string_pretty(&feature).unwrap()
    });
    rewrite_snapshot(&a, "plan.md", |plan| format!("{plan}\nEdited on A.\n"));
    let files = ["feature.json", "plan.md", "execution/run.json"];
    let before: Vec<String> = files
        .iter()
        .map(|rel| read(&b, &format!("{FEATURE}/{rel}")))
        .collect();

    let refused = json(&b, &["feature", "pull", "checkout"], 2);

    assert_eq!(refused["code"], "store.version_too_new", "{refused}");
    for (rel, text) in files.iter().zip(before) {
        assert_eq!(read(&b, &format!("{FEATURE}/{rel}")), text, "{rel}");
    }
}

fn receipt_plan_path(root: &Utf8PathBuf) -> String {
    let receipt: Value =
        serde_json::from_str(&read(root, &format!("{FEATURE}/execution/run.json"))).unwrap();
    receipt["plan_path"].as_str().unwrap().to_owned()
}

fn set_plan_path(a: &Hall, path: &str) {
    let path = path.to_owned();
    rewrite_snapshot(a, "execution/run.json", move |text| {
        let mut receipt: Value = serde_json::from_str(&text).unwrap();
        receipt["plan_path"] = path.clone().into();
        serde_json::to_string_pretty(&receipt).unwrap()
    });
}

#[test]
fn pull_moves_a_plan_path_under_the_other_feature_dir_and_warns_on_any_other() {
    let (a, b) = pulled_run();
    set_plan_path(&a, a.root.join(FEATURE).join("plans/v2.md").as_str());

    json(&b, &["feature", "pull", "checkout"], 0);
    assert_eq!(
        receipt_plan_path(&b),
        b.join(FEATURE).join("plans/v2.md").as_str()
    );

    set_plan_path(&a, "/elsewhere/plan.md");
    let warned = json(&b, &["feature", "pull", "checkout"], 1);
    assert_eq!(warned["warnings"][0]["code"], "feature.pull_plan_path_kept");
    assert!(
        warned["warnings"][0]["what"]
            .as_str()
            .unwrap()
            .contains("/elsewhere/plan.md"),
        "{warned}"
    );
    assert_eq!(receipt_plan_path(&b), "/elsewhere/plan.md");
}
