//! `ivar workflow select` writer reservations: the packet identifier and the
//! listing of open reservations.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::Utf8Path as Path;

use serde_json::{Value, json};

use crate::common::{activate_run, activate_run_as, hall_root, ivar};

const RUN_A: &str = "a1111111-1111-4111-8111-111111111111";
const RUN_B: &str = "b2222222-2222-4222-8222-222222222222";
const RUN_Z: &str = "c3333333-3333-4333-8333-333333333333";

fn init_codex_hall(root: &Path) {
    ivar()
        .current_dir(root)
        .args(["init", "--provider", "codex"])
        .assert()
        .success();
}

/// The plan fingerprint [`activate_run`] gives a run.
const PLAN: &str = "fixture";

fn request(feature: &str, task: &str, run: &str) -> String {
    request_pinned(feature, task, run, PLAN)
}

/// A request from a coordinator that prepared its packet under `plan`.
fn request_pinned(feature: &str, task: &str, run: &str, plan: &str) -> String {
    json!({
        "policy":{"source":"override","fallback_cooldown_seconds":300,
            "targets":[{"provider":"codex","model":"gpt-sol"}]},
        "candidates":[{"index":0,"provider_instance_id":"codex"}],
        "attempted":[],
        "writer":{"feature":feature,"task":task,"run_id":run,"plan_fingerprint":plan}
    })
    .to_string()
}

fn select_raw(root: &Path, request: &str) -> assert_cmd::assert::Assert {
    ivar()
        .current_dir(root)
        .args([
            "workflow",
            "select",
            "implementation",
            "--request-json",
            request,
            "--json",
        ])
        .assert()
}

/// Select as `run`, which becomes the feature's live run first: a second run
/// for the same feature stands for a restart that replaced the first.
fn select(root: &Path, feature: &str, task: &str, run: &str) -> Value {
    activate_run(root, feature, run);
    let out = select_raw(root, &request(feature, task, run)).success();
    serde_json::from_slice(&out.get_output().stdout).unwrap()
}

#[test]
fn workflow_writer_names_one_packet_however_it_is_spelled() {
    let (_guard, root) = hall_root();
    init_codex_hall(&root);
    let first = select(&root, "checkout", "01-implement.md", RUN_A);
    assert_eq!(first["status"], "selected");
    for spelling in [
        "tasks/01-implement.md",
        "01-implement",
        "tasks/01-implement",
    ] {
        let busy = select(&root, "checkout", spelling, RUN_B);
        assert_eq!(busy["status"], "writer_busy", "{spelling}");
        assert_eq!(busy["holder_run_id"], RUN_A, "{spelling}");
    }
    let other = select(&root, "checkout", "02-other.md", RUN_B);
    assert_eq!(other["status"], "selected");
}

#[test]
fn workflow_writer_refuses_a_packet_or_feature_that_is_not_a_name() {
    let (_guard, root) = hall_root();
    init_codex_hall(&root);
    for (feature, task) in [
        ("checkout", "../01-implement.md"),
        ("checkout", "tasks/../01-implement.md"),
        ("checkout", "tasks/sub/01-implement.md"),
        ("checkout", "/abs/01-implement.md"),
        ("checkout", "tasks/"),
        ("checkout", ".md"),
        ("Checkout", "01-implement.md"),
        ("../checkout", "01-implement.md"),
    ] {
        let out = select_raw(&root, &request(feature, task, RUN_A)).failure();
        let body: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
        assert_eq!(body["code"], "workflow.invalid_request", "{feature} {task}");
    }
}

fn writers(root: &Path, feature: &str) -> Value {
    let out = ivar()
        .current_dir(root)
        .args(["workflow", "writers", feature, "--json"])
        .assert()
        .success();
    serde_json::from_slice(&out.get_output().stdout).unwrap()
}

#[test]
fn workflow_writers_lists_the_open_reservations_of_one_feature() {
    let (_guard, root) = hall_root();
    init_codex_hall(&root);
    let empty = writers(&root, "checkout");
    assert_eq!(empty["schema"], "ivar.workflow.writers/1");
    assert_eq!(empty["feature"], "checkout");
    assert_eq!(empty["writers"], json!([]));

    let held = select(&root, "checkout", "tasks/01-implement.md", RUN_A);
    select(&root, "checkout", "02-other.md", RUN_A);
    select(&root, "billing", "01-implement.md", RUN_Z);
    let listed = writers(&root, "checkout");
    let rows = listed["writers"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{listed}");
    assert_eq!(rows[0]["task"], "01-implement");
    assert_eq!(rows[0]["run_id"], RUN_A);
    assert_eq!(rows[0]["attempt_token"], held["attempt_token"]);
    assert_eq!(rows[0]["provider"], "codex");
    assert_eq!(rows[0]["model"], "gpt-sol");
    assert_eq!(rows[0]["instance"], "codex");
    assert_eq!(rows[0]["runner"], "harness");
    assert_eq!(rows[1]["task"], "02-other");

    ivar()
        .current_dir(&root)
        .args([
            "workflow",
            "record",
            held["attempt_token"].as_str().unwrap(),
            "--outcome",
            "succeeded",
            "--json",
        ])
        .assert()
        .success();
    let after = writers(&root, "checkout");
    assert_eq!(after["writers"].as_array().unwrap().len(), 1, "{after}");
    assert_eq!(
        writers(&root, "billing")["writers"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn workflow_writers_refuses_a_name_that_is_not_a_feature() {
    let (_guard, root) = hall_root();
    init_codex_hall(&root);
    let out = ivar()
        .current_dir(&root)
        .args(["workflow", "writers", "../checkout", "--json"])
        .assert()
        .failure();
    let body: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(body["code"], "workflow.invalid_request");
}

fn rename_to_billing(root: &Path) -> assert_cmd::assert::Assert {
    ivar()
        .current_dir(root)
        .args([
            "feature", "rename", "checkout", "--name", "billing", "--json",
        ])
        .assert()
}

#[test]
fn feature_rename_refuses_while_the_feature_holds_writer_reservations() {
    let (_guard, root) = hall_root();
    init_codex_hall(&root);
    ivar()
        .current_dir(&root)
        .args(["feature", "create", "checkout"])
        .assert()
        .success();
    let held = select(&root, "checkout", "01-implement.md", RUN_A);

    let refused = rename_to_billing(&root).failure();
    let body: Value = serde_json::from_slice(&refused.get_output().stdout).unwrap();
    assert_eq!(body["code"], "rename.blocked", "{body}");
    let blocker = body["details"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["scope"] == "workflow")
        .unwrap_or_else(|| panic!("no workflow blocker in {body}"));
    let explanation = blocker["explanation"].as_str().unwrap();
    assert!(explanation.contains("01-implement"), "{explanation}");
    assert!(
        explanation.contains("ivar workflow writers"),
        "{explanation}"
    );
    assert!(root.join(".ivar/features/checkout/feature.json").exists());
    assert!(!root.join(".ivar/features/billing").exists());

    ivar()
        .current_dir(&root)
        .args([
            "workflow",
            "record",
            held["attempt_token"].as_str().unwrap(),
            "--outcome",
            "succeeded",
            "--json",
        ])
        .assert()
        .success();
    rename_to_billing(&root).success();
    assert!(root.join(".ivar/features/billing/feature.json").exists());
}

#[test]
fn workflow_writers_keeps_the_plan_fingerprint_the_packet_was_reserved_under() {
    let (_guard, root) = hall_root();
    init_codex_hall(&root);
    activate_run_as(&root, "checkout", RUN_A, "active", "plan-v1");
    select_raw(
        &root,
        &request_pinned("checkout", "01-implement.md", RUN_A, "plan-v1"),
    )
    .success();
    // `execute accept-revision` changes the fingerprint and keeps the run id.
    activate_run_as(&root, "checkout", RUN_A, "active", "plan-v2");
    select_raw(
        &root,
        &request_pinned("checkout", "02-other.md", RUN_A, "plan-v2"),
    )
    .success();

    let listed = writers(&root, "checkout");
    let rows = listed["writers"].as_array().unwrap();
    assert_eq!(rows[0]["task"], "01-implement");
    assert_eq!(rows[0]["plan_fingerprint"], "plan-v1", "{listed}");
    assert_eq!(rows[1]["task"], "02-other");
    assert_eq!(rows[1]["plan_fingerprint"], "plan-v2", "{listed}");
}

#[test]
fn workflow_select_reserves_a_writer_only_for_an_active_run() {
    let (_guard, root) = hall_root();
    init_codex_hall(&root);
    for status in ["blocked", "diverged"] {
        activate_run_as(&root, "checkout", RUN_A, status, "plan-v1");
        let refused = select_raw(
            &root,
            &request_pinned("checkout", "01-implement.md", RUN_A, "plan-v1"),
        )
        .failure();
        let body: Value = serde_json::from_slice(&refused.get_output().stdout).unwrap();
        assert_eq!(
            body["code"], "workflow.writer_run_not_active",
            "{status}: {body}"
        );
        assert_eq!(
            writers(&root, "checkout")["writers"],
            json!([]),
            "{status} reserved nothing"
        );
    }
    activate_run_as(&root, "checkout", RUN_A, "active", "plan-v1");
    let taken = select_raw(
        &root,
        &request_pinned("checkout", "01-implement.md", RUN_A, "plan-v1"),
    )
    .success();
    let body: Value = serde_json::from_slice(&taken.get_output().stdout).unwrap();
    assert_eq!(body["status"], "selected");
}

fn refusal(assert: &assert_cmd::assert::Assert) -> Value {
    serde_json::from_slice(&assert.get_output().stdout).unwrap()
}

#[test]
fn workflow_select_refuses_a_writer_pinned_to_another_plan() {
    let (_guard, root) = hall_root();
    init_codex_hall(&root);
    activate_run_as(&root, "checkout", RUN_A, "active", "plan-v2");
    // The coordinator prepared the packet under v1; `execute accept-revision`
    // moved the run to v2 and kept its id before this call.
    let stale = select_raw(
        &root,
        &request_pinned("checkout", "01-implement.md", RUN_A, "plan-v1"),
    )
    .failure();
    assert_eq!(refusal(&stale)["code"], "workflow.writer_plan_changed");
    assert_eq!(writers(&root, "checkout")["writers"], json!([]));

    let current = select_raw(
        &root,
        &request_pinned("checkout", "01-implement.md", RUN_A, "plan-v2"),
    )
    .success();
    assert_eq!(refusal(&current)["status"], "selected");
    let listed = writers(&root, "checkout");
    assert_eq!(
        listed["writers"][0]["plan_fingerprint"], "plan-v2",
        "{listed}"
    );
}

#[test]
fn workflow_select_requires_the_plan_fingerprint_of_a_writer() {
    let (_guard, root) = hall_root();
    init_codex_hall(&root);
    activate_run(&root, "checkout", RUN_A);
    let mut body: Value =
        serde_json::from_str(&request("checkout", "01-implement.md", RUN_A)).unwrap();
    for omitted in [true, false] {
        if omitted {
            body["writer"]
                .as_object_mut()
                .unwrap()
                .remove("plan_fingerprint");
        } else {
            body["writer"]["plan_fingerprint"] = json!("");
        }
        let refused = select_raw(&root, &body.to_string()).failure();
        assert_eq!(refusal(&refused)["code"], "workflow.invalid_request");
    }
    assert_eq!(writers(&root, "checkout")["writers"], json!([]));
}

#[test]
fn workflow_select_refuses_a_writer_while_a_rename_is_interrupted() {
    let (_guard, root) = hall_root();
    init_codex_hall(&root);
    activate_run(&root, "checkout", RUN_A);
    let marker = root.join(".ivar/features/checkout/.renaming");
    std::fs::write(&marker, "{}").unwrap();
    let refused = select_raw(&root, &request("checkout", "01-implement.md", RUN_A)).failure();
    let body = refusal(&refused);
    assert_eq!(body["code"], "workflow.writer_rename_pending", "{body}");
    assert_eq!(writers(&root, "checkout")["writers"], json!([]));

    std::fs::remove_file(&marker).unwrap();
    let taken = select_raw(&root, &request("checkout", "01-implement.md", RUN_A)).success();
    assert_eq!(refusal(&taken)["status"], "selected");
}
