//! `ivar workflow resolve`: per-stage model policy and its precedence.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[test]
fn workflow_policy_overrides_only_the_declared_roles() {
    use crate::common::{hall_root, ivar};
    use serde_json::{Value, json};
    let (_guard, root) = hall_root();
    ivar()
        .current_dir(&root)
        .args(["init", "--provider", "claude-code"])
        .assert()
        .success();
    ivar()
        .current_dir(&root)
        .args(["provider", "add", "codex"])
        .assert()
        .success();
    let path = root.join("ivar.json");
    let mut hall: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    hall["workflow"] = json!({"models": {
        "plan": [{"provider": "claude-code", "model": "opus"}],
        "implementation": [{"provider": "claude-code", "model": "sonnet"}],
        "code_review": [{"provider": "codex", "model": "sol"}]
    }});
    std::fs::write(path, serde_json::to_vec(&hall).unwrap()).unwrap();
    std::fs::write(
        root.join(".ivar/local.json"),
        r#"{"workflow":{"models":{
        "implementation":[{"provider":"codex","model":"sol","reasoning_effort":"xhigh"}]
      }}}"#,
    )
    .unwrap();
    let out = ivar()
        .current_dir(&root)
        .args([
            "workflow",
            "resolve",
            "--json",
            "--override-json",
            r#"{"models":{"code_review":[{"provider":"codex","model":"review-sol"},
            {"provider":"codex","model":"review-sol","runner":"codex-cli"}]}}"#,
        ])
        .assert()
        .success();
    let result: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(result["schema"], "ivar.workflow.resolve/1");
    assert_eq!(result["roles"]["plan"]["source"], "hall");
    assert_eq!(result["roles"]["implementation"]["source"], "local");
    assert_eq!(
        result["roles"]["implementation"]["targets"],
        json!([
            {"provider":"codex","model":"sol","reasoning_effort":"xhigh"}
        ])
    );
    assert_eq!(result["roles"]["code_review"]["source"], "override");
    assert_eq!(
        result["roles"]["code_review"]["targets"][0]["model"],
        "review-sol"
    );
    assert!(
        result["roles"]["code_review"]["targets"][0]
            .get("runner")
            .is_none()
    );
    assert_eq!(
        result["roles"]["code_review"]["targets"][1]["runner"],
        "codex-cli"
    );
}

#[test]
fn workflow_policy_keeps_unspecified_roles_inherited_and_rejects_empty_chains() {
    use crate::common::{hall_root, ivar};
    use serde_json::Value;
    let (_guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    let out = ivar()
        .current_dir(&root)
        .args(["workflow", "resolve", "--json"])
        .assert()
        .success();
    let result: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(result["roles"]["implementation"]["source"], "inherit");
    ivar()
        .current_dir(&root)
        .args([
            "workflow",
            "resolve",
            "--override-json",
            r#"{"models":{"plan":[]}}"#,
        ])
        .assert()
        .failure();
    for misplaced in [
        r#"{"models":{"implementation":[{"provider":"codex","model":"sol","runner":"codex-cli"}]}}"#,
        r#"{"models":{"code_review":[{"provider":"claude-code","model":"opus","runner":"codex-cli"}]}}"#,
        r#"{"models":{"code_review":[{"provider":"codex","model":"sol","runner":"codex-cli"},
            {"provider":"codex","model":"sol","runner":"codex-cli"}]}}"#,
    ] {
        ivar()
            .current_dir(&root)
            .args(["workflow", "resolve", "--override-json", misplaced])
            .assert()
            .failure();
    }
}

#[test]
fn workflow_policy_reports_where_the_cooldown_came_from() {
    use crate::common::{hall_root, ivar};
    use serde_json::Value;
    let (_guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    let resolve = |extra: &[&str]| -> Value {
        let out = ivar()
            .current_dir(&root)
            .args(["workflow", "resolve", "--json"])
            .args(extra)
            .assert()
            .success();
        serde_json::from_slice(&out.get_output().stdout).unwrap()
    };
    let none = resolve(&[]);
    assert_eq!(none["fallback_cooldown_seconds"], 300);
    assert_eq!(none["fallback_cooldown_source"], "default");
    std::fs::write(
        root.join(".ivar/local.json"),
        r#"{"workflow":{"fallback_cooldown_seconds":120}}"#,
    )
    .unwrap();
    let local = resolve(&[]);
    assert_eq!(local["fallback_cooldown_seconds"], 120);
    assert_eq!(local["fallback_cooldown_source"], "local");
    let over = resolve(&["--override-json", r#"{"fallback_cooldown_seconds":60}"#]);
    assert_eq!(over["fallback_cooldown_seconds"], 60);
    assert_eq!(over["fallback_cooldown_source"], "override");
}
