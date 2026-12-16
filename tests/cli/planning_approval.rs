//! Approval and Run Receipt behavior when a feature's planning files change.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::Value;

use crate::common::{hall_root, ivar};

const PLAN: &str = "# Checkout\n\n### Wave 1 — Checkout\n\n### Wave 2 — Receipts\n";
const PACKET: &str = "### Task 1: Checkout\n\n**Readers:**\n\n```text\nno readers outside the declared files\n```\n\n- [ ] Verify checkout\n";

fn command(root: &Utf8Path, args: &[&str], code: i32) -> Value {
    let assert = ivar()
        .current_dir(root)
        .env_remove("IVAR_SESSION_ID")
        .args(["--json"])
        .args(args)
        .assert()
        .code(code);
    serde_json::from_slice(&assert.get_output().stdout).expect("command emits JSON")
}

pub(super) fn hall_with_approved_plan_bundle() -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = hall_root();
    command(&root, &["init"], 0);
    command(&root, &["sync"], 0);
    command(&root, &["feature", "create", "checkout"], 0);
    command(&root, &["session", "start", "checkout", "--detached"], 0);
    command(
        &root,
        &["plan", "create", "checkout", "requirements", "plan"],
        0,
    );
    let dir = root.join(".ivar/features/checkout");
    std::fs::write(
        dir.join("requirements.md"),
        "# Requirements\nShip checkout.\n",
    )
    .unwrap();
    std::fs::write(dir.join("plan.md"), PLAN).unwrap();
    std::fs::create_dir_all(dir.join("tasks")).unwrap();
    std::fs::write(dir.join("tasks/01-item.md"), PACKET).unwrap();
    command(&root, &["plan", "approve", "checkout", "requirements"], 0);
    command(&root, &["plan", "approve", "checkout", "plan"], 0);
    (guard, root)
}

#[test]
fn rejects_an_upstream_edit_or_packet_rename() {
    for change in ["requirements", "rename_packet"] {
        let (_guard, root) = hall_with_approved_plan_bundle();
        let dir = root.join(".ivar/features/checkout");
        if change == "requirements" {
            std::fs::write(dir.join("requirements.md"), "# Novo requisito").unwrap();
        } else {
            std::fs::rename(dir.join("tasks/01-item.md"), dir.join("tasks/02-item.md")).unwrap();
        }
        let failure = command(&root, &["feature", "execute", "start", "checkout"], 2);
        assert_eq!(failure["code"], "execute.plan_not_approved");
    }
}

#[test]
fn keeps_a_packet_approved_after_checkbox_progress() {
    let (_guard, root) = hall_with_approved_plan_bundle();
    let packet = root.join(".ivar/features/checkout/tasks/01-item.md");
    let checked = PACKET.replacen("- [ ] ", "- [x] ", 1);
    assert_ne!(PACKET, checked, "the fixture has a progress checkbox");
    std::fs::write(packet, checked).unwrap();

    command(&root, &["feature", "execute", "start", "checkout"], 0);
}

#[test]
fn requires_reapproval_after_any_semantic_bundle_edit() {
    for change in ["edit", "add", "remove", "fenced literal"] {
        let (_guard, root) = hall_with_approved_plan_bundle();
        let dir = root.join(".ivar/features/checkout/tasks");
        let packet = dir.join("01-item.md");
        match change {
            "edit" => std::fs::write(&packet, PACKET.replace("Verify checkout", "Verify receipt"))
                .unwrap(),
            "add" => std::fs::write(dir.join("02-item.md"), PACKET).unwrap(),
            "remove" => std::fs::remove_file(&packet).unwrap(),
            "fenced literal" => {
                std::fs::write(&packet, format!("{PACKET}\n```text\n- [ ] literal\n```\n"))
                    .unwrap();
                approve_plan(&root);
                std::fs::write(&packet, format!("{PACKET}\n```text\n- [x] literal\n```\n"))
                    .unwrap();
            }
            _ => unreachable!(),
        }
        let failure = command(&root, &["feature", "execute", "start", "checkout"], 2);
        assert_eq!(failure["code"], "execute.plan_not_approved", "{change}");
    }
}

#[test]
fn an_upstream_gate_inserted_or_edited_after_approval_blocks_execution() {
    let (_guard, root) = hall_with_approved_plan_bundle();
    let analysis = root.join(".ivar/features/checkout/analysis.md");
    std::fs::write(&analysis, "# Analysis\nReuse checkout.\n").unwrap();
    let start = ["feature", "execute", "start", "checkout"];
    let failure = command(&root, &start, 2);
    assert_eq!(failure["code"], "execute.plan_not_approved");

    command(&root, &["plan", "approve", "checkout", "analysis"], 0);
    approve_plan(&root);
    let started = command(&root, &start, 0);
    std::fs::write(&analysis, "# Analysis\nReuse receipt.\n").unwrap();

    let failure = command(
        &root,
        &["feature", "execute", "start", "checkout", "--resume"],
        2,
    );
    assert_eq!(failure["code"], "execute.plan_not_approved");
    assert_eq!(run_status(&root)["receipts"][0], started["receipt"]);

    command(&root, &["plan", "approve", "checkout", "analysis"], 0);
    approve_plan(&root);
    let resumed = command(
        &root,
        &["feature", "execute", "start", "checkout", "--resume"],
        0,
    );
    assert_eq!(
        resumed["receipt"]["plan_fingerprint"],
        started["receipt"]["plan_fingerprint"]
    );
}

#[test]
fn an_alternate_plan_must_have_its_own_matching_packet_set() {
    let (_guard, root) = hall_with_approved_plan_bundle();
    std::fs::write(root.join("alternate.md"), PLAN).unwrap();
    let start = [
        "feature",
        "execute",
        "start",
        "checkout",
        "--plan",
        "alternate.md",
    ];
    let failure = command(&root, &start, 2);
    assert_eq!(failure["code"], "execute.plan_not_approved");

    std::fs::create_dir(root.join("tasks")).unwrap();
    std::fs::write(root.join("tasks/01-item.md"), PACKET).unwrap();
    let started = command(&root, &start, 0);
    assert!(
        started["receipt"]["plan_path"]
            .as_str()
            .unwrap()
            .ends_with("alternate.md")
    );

    std::fs::write(
        root.join("tasks/01-item.md"),
        PACKET.replace("checkout", "refund"),
    )
    .unwrap();
    assert_eq!(
        command(&root, &["plan", "status", "checkout"], 0)["receipt"]["plan_matches"],
        false
    );
    let failure = command(
        &root,
        &["feature", "execute", "start", "checkout", "--resume"],
        2,
    );
    assert_eq!(failure["code"], "execute.plan_diverged");
    assert_eq!(run_status(&root)["receipts"][0]["status"], "diverged");
}

#[test]
fn a_checkpoint_cannot_advance_an_unapproved_bundle_and_acceptance_repins_it() {
    let (_guard, root) = hall_with_approved_plan_bundle();
    let started = command(&root, &["feature", "execute", "start", "checkout"], 0);
    checkpoint(&root, "1", 0);
    let packet = root.join(".ivar/features/checkout/tasks/01-item.md");
    std::fs::write(&packet, PACKET.replace("checkout", "receipt")).unwrap();

    let plan = command(&root, &["plan", "status", "checkout"], 0);
    assert_eq!(plan["gates"][1]["state"], "needs_revision");
    assert_eq!(plan["receipt"]["plan_matches"], false);
    assert_eq!(run_status(&root)["plan_matches"], false);
    assert_eq!(checkpoint(&root, "2", 2)["code"], "execute.plan_diverged");

    let status = run_status(&root);
    let receipt = &status["receipts"][0];
    assert_eq!(receipt["status"], "diverged");
    assert_eq!(
        receipt["plan_fingerprint"],
        started["receipt"]["plan_fingerprint"]
    );
    assert_eq!(
        receipt["checkpoints"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|row| row["wave"]["number"].as_u64())
            .collect::<Vec<_>>(),
        [1]
    );

    let accept = ["feature", "execute", "accept-revision", "checkout"];
    assert_eq!(
        command(&root, &accept, 2)["code"],
        "execute.plan_not_approved"
    );
    approve_plan(&root);
    let accepted = command(&root, &accept, 0);
    assert_eq!(accepted["receipt"]["status"], "blocked");
    assert_ne!(
        accepted["receipt"]["plan_fingerprint"],
        started["receipt"]["plan_fingerprint"]
    );
    command(
        &root,
        &["feature", "execute", "start", "checkout", "--resume"],
        0,
    );
    checkpoint(&root, "2", 0);
}

#[test]
fn finishing_a_changed_bundle_preserves_the_report_without_finishing() {
    let (_guard, root) = hall_with_approved_plan_bundle();
    command(&root, &["feature", "execute", "start", "checkout"], 0);
    std::fs::remove_file(root.join(".ivar/features/checkout/tasks/01-item.md")).unwrap();
    let failure = finish(&root, "succeeded", 2);
    assert_eq!(failure["code"], "execute.plan_diverged");
    let run = run_status(&root);
    let receipt = &run["receipts"][0];
    assert_eq!(receipt["status"], "diverged");
    let checkpoint = receipt["checkpoints"].as_array().unwrap().last().unwrap();
    assert_eq!(checkpoint["report"]["summary"], "checkout verified");
}

#[test]
fn a_succeeded_finish_with_a_failed_check_is_refused_and_a_corrected_one_accepted() {
    let (_guard, root) = hall_with_approved_plan_bundle();
    command(&root, &["feature", "execute", "start", "checkout"], 0);
    let send = |status: &str, code: i32| {
        std::fs::write(
            root.join("report.json"),
            format!(
                r#"{{"summary":"s","tasks":[{{"title":"t","status":"completed","result":"ok"}}],
                "verification":[{{"command":"cargo test","status":"passed","summary":"p"}},
                {{"command":"cargo test","status":"{status}","summary":"SECRET-TEXT"}}]}}"#
            ),
        )
        .unwrap();
        command(
            &root,
            &[
                "feature",
                "execute",
                "finish",
                "checkout",
                "--report-json",
                "report.json",
                "--outcome",
                "succeeded",
            ],
            code,
        )
    };
    let refused = send("failed", 2);
    assert_eq!(refused["code"], "execute.report_inconsistent");
    assert!(refused.to_string().contains("failed_check"));
    assert!(!refused.to_string().contains("SECRET-TEXT"));
    assert_eq!(run_status(&root)["receipts"][0]["status"], "active");
    send("skipped", 0);
}

#[test]
fn packetless_approval_does_not_grant_a_legacy_blocked_run_approval_for_packets() {
    let (_guard, root) = hall_with_approved_plan_bundle();
    let path = root.join(".ivar/features/checkout/tasks/01-item.md");
    std::fs::remove_file(&path).unwrap();
    approve_plan(&root);
    let started = command(&root, &["feature", "execute", "start", "checkout"], 0);
    let legacy_hash = started["receipt"]["plan_fingerprint"].as_str().unwrap();
    assert_eq!(legacy_hash.len(), 64);
    finish(&root, "blocked", 0);
    std::fs::write(path, PACKET).unwrap();

    let resume = ["feature", "execute", "start", "checkout", "--resume"];
    assert_eq!(command(&root, &resume, 2)["code"], "execute.plan_diverged");
    let status = run_status(&root);
    assert_eq!(status["receipts"][0]["status"], "diverged");
    assert_eq!(status["receipts"][0]["plan_fingerprint"], legacy_hash);

    approve_plan(&root);
    command(
        &root,
        &["feature", "execute", "accept-revision", "checkout"],
        0,
    );
    let active = command(&root, &resume, 0);
    assert_ne!(active["receipt"]["plan_fingerprint"], legacy_hash);
}

#[test]
fn closing_preserves_only_the_bundle_that_was_still_approved() {
    for edited in [false, true] {
        let (_guard, root) = hall_with_approved_plan_bundle();
        if edited {
            let path = root.join(".ivar/features/checkout/tasks/01-item.md");
            std::fs::write(path, PACKET.replace("checkout", "receipt")).unwrap();
        }
        command(
            &root,
            &["feature", "close", "checkout", "--outcome", "abandoned"],
            0,
        );
        let status = command(&root, &["plan", "status", "checkout"], 0);
        let expected = if edited { "needs_revision" } else { "approved" };
        assert_eq!(status["gates"][1]["state"], expected);
    }
}

fn approve_plan(root: &Utf8Path) {
    command(root, &["plan", "approve", "checkout", "plan"], 0);
}

fn run_status(root: &Utf8Path) -> Value {
    command(root, &["feature", "execute", "status", "checkout"], 0)
}

fn checkpoint(root: &Utf8Path, wave: &str, code: i32) -> Value {
    command(
        root,
        &[
            "feature",
            "execute",
            "checkpoint",
            "checkout",
            "--wave",
            wave,
            "--summary",
            "verified",
        ],
        code,
    )
}

fn finish(root: &Utf8Path, outcome: &str, code: i32) -> Value {
    std::fs::write(
        root.join("report.json"),
        r#"{
        "summary":"checkout verified",
        "tasks":[{"title":"checkout","status":"completed","result":"ok"}],
        "verification":[{"command":"cargo test","status":"passed","summary":"pass"}]
    }"#,
    )
    .unwrap();
    command(
        root,
        &[
            "feature",
            "execute",
            "finish",
            "checkout",
            "--report-json",
            "report.json",
            "--outcome",
            outcome,
        ],
        code,
    )
}
