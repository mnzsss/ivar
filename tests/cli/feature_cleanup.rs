//! Integration tests for `ivar feature cleanup --preview` against a forge.
//!
//! The forge answer is what decides whether a branch ahead of its base is
//! nonetheless delivered, and reading it means running `gh`. These tests drive
//! the compiled binary with the fake `gh` first on `PATH`, which is the only
//! way that path is exercised without the real GitHub CLI.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::common::{FakeGh, hall_root, ivar};
use crate::delivery_support::{ivar_on_github, setup_deliver_hall};
use crate::planning_approval::hall_with_approved_plan_bundle;
use camino::{Utf8Path, Utf8PathBuf};
use serde_json::Value;

const PR_URL: &str = "https://github.com/acme/pull/1";

fn preview_with_pr_state(state: &str) -> serde_json::Value {
    let (guard, root) = hall_root();
    setup_deliver_hall(&root);
    crate::common::record_memory_review(&root, "checkout");
    let fake = FakeGh::install(&root);
    let bare: Utf8PathBuf = root.join(".ivar/repos/api/.bare");
    fake.set_existing_pr(&bare, "checkout", PR_URL, "main", state);

    let output = ivar_on_github(&fake, &[])
        .current_dir(&root)
        .args(["feature", "cleanup", "checkout", "--preview", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    assert!(
        fake.log().contains("pr list --head checkout --state all"),
        "cleanup must ask the forge about the branch, log was: {}",
        fake.log()
    );
    drop(guard);
    serde_json::from_slice(&output).expect("valid json")
}

fn unmerged_blocker(preview: &serde_json::Value) -> Option<&serde_json::Value> {
    preview["blockers"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|blocker| blocker["kind"] == "unmerged_commits")
}

#[test]
fn a_merged_pull_request_for_the_local_head_makes_the_repo_delivered() {
    let value = preview_with_pr_state("MERGED");
    let preview = &value["preview"];

    assert_eq!(preview["repos"][0]["repo"], "api");
    assert_eq!(
        preview["repos"][0]["is_delivered"], true,
        "a merged PR for this exact head delivers the repo: {preview}"
    );
    assert!(
        unmerged_blocker(preview).is_none(),
        "the forge answer must remove the unmerged-commits blocker: {preview}"
    );
}

#[test]
fn an_open_pull_request_keeps_the_blocker_and_names_the_forge_reason() {
    let value = preview_with_pr_state("OPEN");
    let preview = &value["preview"];

    assert_eq!(preview["repos"][0]["is_delivered"], false);
    let blocker = unmerged_blocker(preview).expect("unmerged-commits blocker");
    assert_eq!(blocker["repo"], "api");
    assert_eq!(blocker["effective_base"], "main");
    assert_eq!(blocker["commits"], 1);
    let forge = blocker["forge"].as_str().expect("a forge reason");
    assert!(
        forge.contains('1') && forge.to_lowercase().contains("open"),
        "the forge reason must name the pull request and its state, got: {forge}"
    );
}

#[test]
fn a_parent_and_its_abandoned_subfeature_are_cleaned_up_with_one_record() {
    let (guard, root) = hall_root();
    setup_deliver_hall(&root);
    crate::common::record_memory_review(&root, "checkout");
    let fake = FakeGh::install(&root);
    let bare: Utf8PathBuf = root.join(".ivar/repos/api/.bare");
    fake.set_existing_pr(&bare, "checkout", PR_URL, "main", "MERGED");
    for args in [
        &["feature", "create", "child", "--parent", "checkout"][..],
        &["feature", "close", "child", "--outcome", "abandoned"][..],
    ] {
        ivar_on_github(&fake, &[])
            .current_dir(&root)
            .args(args)
            .assert()
            .success();
    }

    // Preview the parent — verify child is listed in preview.descendants
    let preview_output = ivar_on_github(&fake, &[])
        .current_dir(&root)
        .args(["feature", "cleanup", "checkout", "--preview", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let preview_val: serde_json::Value = serde_json::from_slice(&preview_output).unwrap();
    let preview = &preview_val["preview"];
    assert_eq!(preview["descendants"][0]["feature"], "child");

    let fingerprint = preview["fingerprint"].as_str().unwrap();
    let record_dir = root.join("docs/memory/update");
    std::fs::create_dir_all(&record_dir).unwrap();
    let record_path = record_dir.join("001-checkout.cleanup.json");
    let record_json = serde_json::json!({
        "schema_version": 1,
        "feature": "checkout",
        "branch": "checkout",
        "fingerprint": fingerprint,
        "approvals": {
            "delivery": { "approved": true, "at": "2026-08-28T12:00:00Z" },
            "documentation": { "decision": "not_required", "paths": [], "reason": "Internal refactor", "at": "2026-08-28T12:05:00Z" },
            "teardown": { "approved": true, "at": "2026-08-28T12:10:00Z" }
        },
        "outcome": null
    });
    std::fs::write(
        &record_path,
        serde_json::to_string_pretty(&record_json).unwrap(),
    )
    .unwrap();
    // Apply cleanup
    ivar_on_github(&fake, &[])
        .current_dir(&root)
        .args([
            "feature",
            "cleanup",
            "checkout",
            "--record",
            "docs/memory/update/001-checkout.cleanup.json",
            "--json",
        ])
        .assert()
        .success();

    assert!(!root.join(".ivar/features/checkout").exists());
    assert!(!root.join(".ivar/features/child").exists());
    drop(guard);
}

fn cleanup_json(root: &Utf8Path, feature: &str, args: &[&str], code: i32) -> Value {
    let output = ivar()
        .current_dir(root)
        .args(["feature", "cleanup", feature])
        .args(args)
        .arg("--json")
        .assert()
        .code(code);
    serde_json::from_slice(&output.get_output().stdout).expect("valid json")
}

#[test]
fn a_delivered_hall_only_feature_with_an_approved_plan_is_cleaned_up() {
    let (_guard, root) = hall_with_approved_plan_bundle();
    for args in [
        &["plan", "create", "checkout", "analysis"][..],
        &["plan", "approve", "checkout", "analysis"],
        &["plan", "approve", "checkout", "plan"],
    ] {
        ivar().current_dir(&root).args(args).assert().success();
    }
    let before_close = cleanup_json(&root, "checkout", &["--preview"], 1);
    assert!(
        before_close["preview"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|blocker| blocker["kind"] == "empty_feature")
    );

    let output = ivar()
        .current_dir(&root)
        .args([
            "feature",
            "close",
            "checkout",
            "--outcome",
            "delivered",
            "--json",
        ])
        .assert()
        .success();
    let closed: Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    let value = cleanup_json(&root, "checkout", &["--preview"], 1);
    let preview = &value["preview"];
    assert!(preview.get("blockers").is_none(), "{preview}");
    assert_eq!(preview["repos"], serde_json::json!([]));
    let fingerprint = preview["fingerprint"].as_str().unwrap();
    assert_eq!(fingerprint.len(), 64);
    assert!(fingerprint.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(
        preview["fingerprint"],
        before_close["preview"]["fingerprint"]
    );
    assert_eq!(value["close"]["outcome"], "delivered");
    assert_eq!(value["close"]["closed_at"], closed["closed_at"]);
    assert!(!value["close"]["closed_at"].as_str().unwrap().is_empty());

    let record_path = write_approved_record(&root, &value);
    let applied = cleanup_json(&root, "checkout", &["--record", record_path], 1);
    assert_eq!(applied["apply_outcome"]["feature_removed"], true);
    assert!(!root.join(".ivar/features/checkout").exists());
}

#[test]
fn an_empty_feature_stays_blocked_without_an_approved_plan() {
    let (_guard, root) = hall_root();
    for args in [&["init"][..], &["feature", "create", "checkout"]] {
        ivar().current_dir(&root).args(args).assert().success();
    }
    let unclosed = cleanup_json(&root, "checkout", &["--preview"], 1);
    assert_eq!(unclosed["preview"]["blockers"][0]["kind"], "empty_feature");
    assert!(unclosed.get("close").is_none());

    ivar()
        .current_dir(&root)
        .args(["feature", "close", "checkout", "--outcome", "delivered"])
        .assert()
        .success();
    let closed = cleanup_json(&root, "checkout", &["--preview"], 1);
    assert_eq!(closed["preview"]["blockers"][0]["kind"], "empty_feature");
    assert!(closed.get("close").is_none());
}

#[test]
fn a_reviewed_hall_only_feature_is_cleaned_up_without_repos() {
    let (guard, root) = hall_root();
    crate::common::ivar()
        .current_dir(&root)
        .arg("init")
        .assert()
        .success();
    crate::common::ivar()
        .current_dir(&root)
        .args(["feature", "create", "hall-md-slim"])
        .assert()
        .success();

    // Without a review the feature has no recorded work: still blocked.
    let blocked = cleanup_json(&root, "hall-md-slim", &["--preview"], 1);
    assert_eq!(blocked["preview"]["blockers"][0]["kind"], "empty_feature");

    crate::common::record_memory_review(&root, "hall-md-slim");
    let value = cleanup_json(&root, "hall-md-slim", &["--preview"], 0);
    let preview = &value["preview"];
    assert_eq!(value["ok"], true);
    assert!(
        preview.get("blockers").is_none(),
        "a reviewed hall-only feature is eligible: {preview}"
    );
    assert_eq!(preview["repos"], serde_json::json!([]));

    let record_path = write_approved_record(&root, &value);
    cleanup_json(&root, "hall-md-slim", &["--record", record_path], 0);

    assert!(!root.join(".ivar/features/hall-md-slim").exists());
    let record: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join(record_path)).unwrap()).unwrap();
    assert_eq!(record["schema_version"], 2);
    assert_eq!(record["outcome"]["feature_removed"], true);
    assert_eq!(record["outcome"]["worktrees"], serde_json::json!([]));
    assert_eq!(record["outcome"]["branches"], serde_json::json!([]));
    drop(guard);
}

fn write_approved_record<'a>(root: &Utf8Path, value: &'a Value) -> &'a str {
    let record_path = value["record_path"].as_str().unwrap();
    std::fs::create_dir_all(root.join("docs/memory/update")).unwrap();
    let preview = &value["preview"];
    std::fs::write(
        root.join(record_path),
        serde_json::to_string_pretty(&serde_json::json!({
            "schema_version": 2,
            "feature": preview["feature"],
            "branch": preview["branch"],
            "fingerprint": preview["fingerprint"],
            "approvals": {
                "delivery": { "approved": true, "at": "2026-08-28T12:00:00Z" },
                "teardown": { "approved": true, "at": "2026-08-28T12:10:00Z" }
            },
            "outcome": null
        }))
        .unwrap(),
    )
    .unwrap();

    record_path
}
