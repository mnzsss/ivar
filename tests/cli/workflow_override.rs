//! `ivar workflow resolve --feature`: a run's explicit override outlives the
//! invocation that gave it, and only for that run.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::Utf8Path;
use serde_json::{Value, json};

use crate::feature_remote::{hall_a, json as run_json, start_run};

fn override_provider(root: &Utf8Path) -> String {
    let hall: Value =
        serde_json::from_slice(&std::fs::read(root.join("ivar.json")).unwrap()).unwrap();
    hall["providers"]["available"][0]
        .as_str()
        .unwrap()
        .to_owned()
}

/// An override for `implementation` on a provider the hall registers.
fn override_json(root: &Utf8Path) -> String {
    let provider = override_provider(root);
    json!({"models":{"implementation":[{"provider":provider,"model":"gpt-sol"}]}}).to_string()
}

fn resolve(root: &Utf8Path, args: &[&str]) -> Value {
    let mut full = vec!["workflow", "resolve", "--feature", "checkout"];
    full.extend_from_slice(args);
    run_json(root, &full, 0)
}

fn implementation(resolved: &Value) -> (String, Value) {
    let role = &resolved["roles"]["implementation"];
    (
        role["source"].as_str().unwrap().to_owned(),
        role["targets"].clone(),
    )
}

#[test]
fn workflow_override_is_reapplied_by_the_next_invocation_of_the_same_run() {
    let a = hall_a();
    start_run(&a.root);

    let first = resolve(&a.root, &["--override-json", &override_json(&a.root)]);
    assert_eq!(implementation(&first).0, "override");

    // A fresh invocation, as another coordinator resuming the receipt would make.
    let resumed = resolve(&a.root, &[]);
    let (source, targets) = implementation(&resumed);
    assert_eq!(source, "override", "{resumed}");
    assert_eq!(
        targets,
        json!([{"provider":override_provider(&a.root),"model":"gpt-sol"}])
    );
    assert_eq!(resumed["override_run_id"], first["override_run_id"]);
    assert!(first["override_run_id"].is_string(), "{first}");

    // The hall-wide resolve, with no feature, never sees a run's override.
    let hall = run_json(&a.root, &["workflow", "resolve"], 0);
    assert_ne!(implementation(&hall).0, "override");

    // The override is a file of the feature's execution state, so it travels
    // with the receipt.
    assert!(
        a.root
            .join(".ivar/features/checkout/execution/workflow-override.json")
            .is_file()
    );
}

#[test]
fn workflow_override_is_not_inherited_by_a_new_run() {
    let a = hall_a();
    start_run(&a.root);
    resolve(&a.root, &["--override-json", &override_json(&a.root)]);

    run_json(
        &a.root,
        &["feature", "execute", "start", "checkout", "--restart"],
        0,
    );
    let fresh = resolve(&a.root, &[]);
    assert_ne!(implementation(&fresh).0, "override", "{fresh}");
    assert!(fresh.get("override_run_id").is_none(), "{fresh}");
}

#[test]
fn workflow_override_without_a_run_is_used_once_and_not_kept() {
    let a = hall_a();
    let once = resolve(&a.root, &["--override-json", &override_json(&a.root)]);
    assert_eq!(implementation(&once).0, "override");
    assert!(once.get("override_run_id").is_none(), "{once}");
    assert_ne!(implementation(&resolve(&a.root, &[])).0, "override");
}
