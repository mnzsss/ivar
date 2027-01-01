//! `ivar workflow select` takes a writer only from the feature's live run.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::Utf8Path;
use serde_json::{Value, json};

use crate::common::ivar;
use crate::feature_remote::{hall_a, json as run_json, start_run};

fn current_run(root: &Utf8Path) -> String {
    let receipt: Value = serde_json::from_slice(
        &std::fs::read(root.join(".ivar/features/checkout/execution/run.json")).unwrap(),
    )
    .unwrap();
    receipt["id"].as_str().unwrap().to_owned()
}

/// The plan fingerprint of the feature's current receipt, when it has one: what a coordinator of
/// the live run read from `execute status` and pins its packets to.
fn current_plan(root: &Utf8Path) -> String {
    std::fs::read(root.join(".ivar/features/checkout/execution/run.json"))
        .ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .and_then(|receipt| receipt["plan_fingerprint"].as_str().map(str::to_owned))
        .unwrap_or_else(|| "no-run".to_owned())
}

fn select_as(root: &Utf8Path, run: &str) -> assert_cmd::assert::Assert {
    select_from(root, run, None)
}

fn select_from(root: &Utf8Path, run: &str, thread: Option<&str>) -> assert_cmd::assert::Assert {
    let plan = current_plan(root);
    let hall: Value =
        serde_json::from_slice(&std::fs::read(root.join("ivar.json")).unwrap()).unwrap();
    let provider = hall["providers"]["available"][0].as_str().unwrap();
    let request = json!({
        "policy":{"source":"override","fallback_cooldown_seconds":300,
            "targets":[{"provider":provider,"model":"gpt-sol"}]},
        "candidates":[{"index":0,"provider_instance_id":provider}],
        "attempted":[],
        "writer":{"feature":"checkout","task":"01-item.md","run_id":run,"plan_fingerprint":plan}
    })
    .to_string();
    let mut command = ivar();
    if let Some(thread) = thread {
        command.env("T3CODE_THREAD_ID", thread);
    }
    command
        .current_dir(root)
        .env_remove("IVAR_SESSION_ID")
        .args([
            "workflow",
            "select",
            "implementation",
            "--request-json",
            &request,
            "--json",
        ])
        .assert()
}

fn body(assert: &assert_cmd::assert::Assert) -> Value {
    serde_json::from_slice(&assert.get_output().stdout).unwrap()
}

#[test]
fn workflow_select_refuses_a_writer_from_a_superseded_run() {
    let a = hall_a();
    start_run(&a.root);
    let old = current_run(&a.root);
    run_json(
        &a.root,
        &["feature", "execute", "start", "checkout", "--restart"],
        0,
    );
    let new = current_run(&a.root);
    assert_ne!(old, new);

    let refused = select_as(&a.root, &old).failure();
    assert_eq!(
        body(&refused)["code"],
        "workflow.writer_run_superseded",
        "{}",
        body(&refused)
    );
    // The refusal reserved nothing: the live run takes the packet.
    let taken = select_as(&a.root, &new).success();
    assert_eq!(body(&taken)["status"], "selected");
}

#[test]
fn workflow_select_refuses_a_writer_when_the_feature_has_no_live_run() {
    let a = hall_a();
    let stranger = "0b6f3a52-7c1e-4a38-9d0f-5a1c2e3f4b60";
    let none = select_as(&a.root, stranger).failure();
    assert_eq!(body(&none)["code"], "workflow.writer_run_superseded");
}

#[test]
fn workflow_select_refuses_a_writer_from_another_thread_and_reserves_nothing() {
    let a = hall_a();
    start_run(&a.root);
    // `start_run` ran outside T3: resume so the run records a thread.
    ivar()
        .current_dir(&a.root)
        .env_remove("IVAR_SESSION_ID")
        .env("T3CODE_THREAD_ID", "thread-a")
        .args(["feature", "execute", "start", "checkout", "--resume"])
        .assert()
        .success();
    let run = current_run(&a.root);

    let refused = select_from(&a.root, &run, Some("thread-b")).failure();

    assert_eq!(
        body(&refused)["code"],
        "workflow.writer_run_coordinated_elsewhere",
        "{}",
        body(&refused)
    );
    let taken = select_from(&a.root, &run, Some("thread-a")).success();
    assert_eq!(body(&taken)["status"], "selected");
}
