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

use crate::common::{hall_root, ivar};

fn init_codex_hall(root: &Path) {
    ivar()
        .current_dir(root)
        .args(["init", "--provider", "codex"])
        .assert()
        .success();
}

fn request(feature: &str, task: &str, run: &str) -> String {
    json!({
        "policy":{"source":"override","fallback_cooldown_seconds":300,
            "targets":[{"provider":"codex","model":"gpt-sol"}]},
        "candidates":[{"index":0,"provider_instance_id":"codex"}],
        "attempted":[],
        "writer":{"feature":feature,"task":task,"run_id":run}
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

fn select(root: &Path, feature: &str, task: &str, run: &str) -> Value {
    let out = select_raw(root, &request(feature, task, run)).success();
    serde_json::from_slice(&out.get_output().stdout).unwrap()
}

#[test]
fn workflow_writer_names_one_packet_however_it_is_spelled() {
    let (_guard, root) = hall_root();
    init_codex_hall(&root);
    let first = select(&root, "checkout", "01-implement.md", "run-a");
    assert_eq!(first["status"], "selected");
    for spelling in [
        "tasks/01-implement.md",
        "01-implement",
        "tasks/01-implement",
    ] {
        let busy = select(&root, "checkout", spelling, "run-b");
        assert_eq!(busy["status"], "writer_busy", "{spelling}");
        assert_eq!(busy["holder_run_id"], "run-a", "{spelling}");
    }
    let other = select(&root, "checkout", "02-other.md", "run-b");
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
        let out = select_raw(&root, &request(feature, task, "run-a")).failure();
        let body: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
        assert_eq!(body["code"], "workflow.invalid_request", "{feature} {task}");
    }
}
