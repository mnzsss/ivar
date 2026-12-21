//! `ivar workflow select` and `ivar workflow record`: fallback and the
//! cooldown that lasts between invocations.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[test]
fn workflow_cooldown_is_shared_across_stages_and_invocations() {
    use crate::common::{hall_root, ivar};
    use serde_json::{Value, json};
    let (_guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    for provider in ["opencode", "codex"] {
        ivar()
            .current_dir(&root)
            .args(["provider", "add", provider])
            .assert()
            .success();
    }
    let req = json!({
        "policy": {"source":"override","fallback_cooldown_seconds":300,"targets":[
            {"provider":"opencode","model":"opencode/deepseek"},
            {"provider":"codex","model":"gpt-sol"}
        ]},
        "candidates":[
            {"index":0,"provider_instance_id":"opencode"},
            {"index":1,"provider_instance_id":"codex"}
        ],
        "attempted":[]
    })
    .to_string();
    let select = |stage| -> Value {
        let out = ivar()
            .current_dir(&root)
            .args([
                "workflow",
                "select",
                stage,
                "--request-json",
                &req,
                "--json",
            ])
            .assert()
            .success();
        serde_json::from_slice(&out.get_output().stdout).unwrap()
    };
    let first = select("implementation");
    assert_eq!(first["index"], 0);
    ivar()
        .current_dir(&root)
        .args([
            "workflow",
            "record",
            first["attempt_token"].as_str().unwrap(),
            "--outcome",
            "instance_rate_limited",
            "--json",
        ])
        .assert()
        .success();
    let next = select("code_review");
    assert_eq!(next["status"], "selected");
    assert_eq!(next["index"], 1);
}

#[test]
fn workflow_cooldown_reserves_one_writer_per_feature_and_packet() {
    use crate::common::{activate_run, hall_root, ivar};
    use serde_json::{Value, json};
    const RUN_A: &str = "a1111111-1111-4111-8111-111111111111";
    const RUN_B: &str = "b2222222-2222-4222-8222-222222222222";
    let (_guard, root) = hall_root();
    ivar()
        .current_dir(&root)
        .args(["init", "--provider", "codex"])
        .assert()
        .success();
    let select = |run: &str| -> Value {
        // The run asking is the feature's live run; a later one replaced it.
        activate_run(&root, "checkout", run);
        let request = json!({
            "policy":{"source":"override","fallback_cooldown_seconds":300,
                "targets":[{"provider":"codex","model":"gpt-sol"}]},
            "candidates":[{"index":0,"provider_instance_id":"codex"}],
            "attempted":[],
            "writer":{"feature":"checkout","task":"01-implement.md","run_id":run,"plan_fingerprint":"fixture"}
        })
        .to_string();
        let out = ivar()
            .current_dir(&root)
            .args([
                "workflow",
                "select",
                "implementation",
                "--request-json",
                &request,
                "--json",
            ])
            .assert()
            .success();
        serde_json::from_slice(&out.get_output().stdout).unwrap()
    };
    let first = select(RUN_A);
    assert_eq!(first["status"], "selected");
    let token = first["attempt_token"].as_str().unwrap();
    let busy = select(RUN_B);
    assert_eq!(busy["status"], "writer_busy");
    // The holder is named, so an orphaned reservation can be reconciled.
    assert_eq!(busy["holder_attempt_token"], token);
    assert_eq!(busy["holder_run_id"], RUN_A);
    ivar()
        .current_dir(&root)
        .args([
            "workflow",
            "record",
            token,
            "--terminal-json",
            r#"{"status":"running","run_id":"child-run","error_items":[]}"#,
            "--json",
        ])
        .assert()
        .failure();
    assert_eq!(select(RUN_B)["status"], "writer_busy");
    ivar()
        .current_dir(&root)
        .args([
            "workflow",
            "record",
            token,
            "--outcome",
            "cancelled",
            "--json",
        ])
        .assert()
        .success();
    assert_eq!(select(RUN_B)["status"], "selected");
}

#[test]
fn workflow_cooldown_classifies_a_captured_t3_failure() {
    use crate::common::{hall_root, ivar};
    use serde_json::{Value, json};
    let (_guard, root) = hall_root();
    ivar()
        .current_dir(&root)
        .args(["init", "--provider", "claude-code"])
        .assert()
        .success();
    let request = json!({
        "policy":{"source":"override","fallback_cooldown_seconds":300,
            "targets":[{"provider":"claude-code","model":"claude-opus-5-5"}]},
        "candidates":[{"index":0,"provider_instance_id":"claudeAgent"}],
        "attempted":[]
    })
    .to_string();
    let select = || -> Value {
        let out = ivar()
            .current_dir(&root)
            .args([
                "workflow",
                "select",
                "plan",
                "--request-json",
                &request,
                "--json",
            ])
            .assert()
            .success();
        serde_json::from_slice(&out.get_output().stdout).unwrap()
    };
    let quota = "Claude API rate limit reached. Try again later.";
    let error = |kind, run, text, truncated| {
        json!({
            "type":kind,"status":"failed","runId":run,"textTruncated":truncated,"text":text
        })
    };
    let cases = [
        (json!([]), "task_failed"),
        (
            json!([error("tool_error", "probe", quota, false)]),
            "task_failed",
        ),
        (
            json!([error("error", "other", quota, false)]),
            "task_failed",
        ),
        (
            json!([error("error", "probe", "429 in task output", false)]),
            "task_failed",
        ),
        (json!([error("error", "probe", quota, true)]), "task_failed"),
        (
            json!([error("error", "probe", quota, false)]),
            "instance_rate_limited",
        ),
    ];
    for (error_items, want) in cases {
        let choice = select();
        assert_eq!(choice["status"], "selected");
        let terminal = json!({
            "status":"failed","run_id":"probe","error_items":error_items
        })
        .to_string();
        let out = ivar()
            .current_dir(&root)
            .args([
                "workflow",
                "record",
                choice["attempt_token"].as_str().unwrap(),
                "--terminal-json",
                &terminal,
                "--json",
            ])
            .assert()
            .success();
        let result: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
        assert_eq!(result["outcome"], want);
        if want == "task_failed" {
            assert!(result.get("scope").is_none());
            assert!(result.get("retry_at").is_none());
        }
    }
    let blocked = select();
    assert_eq!(blocked["status"], "cooling_down");
    assert!(blocked["retry_at"].as_u64().unwrap() > 0);
}

#[test]
fn workflow_cooldown_classifies_a_writer_failure_by_the_childs_run() {
    const EXEC_RUN: &str = "8e5ee774-0000-4000-8000-0000000000f1";
    use crate::common::{activate_run, hall_root, ivar};
    use serde_json::{Value, json};
    let (_guard, root) = hall_root();
    ivar()
        .current_dir(&root)
        .args(["init", "--provider", "claude-code"])
        .assert()
        .success();
    activate_run(&root, "f", EXEC_RUN);
    let request = json!({
        "policy":{"source":"override","fallback_cooldown_seconds":300,
            "targets":[
                {"provider":"claude-code","model":"claude-opus-5-5"},
                {"provider":"claude-code","model":"claude-sonnet-5-5"}
            ]},
        "candidates":[
            {"index":0,"provider_instance_id":"claudeAgent"},
            {"index":1,"provider_instance_id":"claudeAgentB"}
        ],
        "attempted":[],
        "writer":{"feature":"f","task":"01-x","run_id":EXEC_RUN,"plan_fingerprint":"fixture"}
    })
    .to_string();
    let select = || -> Value {
        let out = ivar()
            .current_dir(&root)
            .args([
                "workflow",
                "select",
                "implementation",
                "--request-json",
                &request,
                "--json",
            ])
            .assert()
            .success();
        serde_json::from_slice(&out.get_output().stdout).unwrap()
    };
    let first = select();
    assert_eq!(first["status"], "selected");
    assert_eq!(select()["status"], "writer_busy");
    let child = "run:thread:child:ordinal:1";
    let terminal = json!({
        "status":"failed","run_id":child,
        "error_items":[{"type":"error","status":"failed","runId":child,"textTruncated":false,
            "text":"Claude API rate limit reached. Try again later."}]
    })
    .to_string();
    let out = ivar()
        .current_dir(&root)
        .args([
            "workflow",
            "record",
            first["attempt_token"].as_str().unwrap(),
            "--terminal-json",
            &terminal,
            "--json",
        ])
        .assert()
        .success();
    let result: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(result["outcome"], "instance_rate_limited");
    // The reservation is released: the packet is no longer `writer_busy`, and the
    // rate-limited instance is skipped in favour of the other candidate.
    let next = select();
    assert_eq!(next["status"], "selected");
    assert_eq!(next["index"], 1);
}

#[test]
fn workflow_cooldown_classifies_a_captured_codex_cli_failure() {
    use crate::common::{hall_root, ivar};
    use serde_json::{Value, json};
    let (_guard, root) = hall_root();
    ivar()
        .current_dir(&root)
        .args(["init", "--provider", "codex"])
        .assert()
        .success();
    let request = json!({
        "policy":{"source":"override","fallback_cooldown_seconds":300,
            "targets":[{"provider":"codex","model":"gpt-6.2-sol","runner":"codex-cli"}]},
        "candidates":[{"index":0,"provider_instance_id":"codex-cli"}],
        "attempted":[]
    })
    .to_string();
    // Captured from codex-cli 0.179.0 with `-m no-such-model-xyz review`, exit 1.
    let refused =
        "ERROR: The 'gpt-6.2-sol' model is not supported when using Codex with a ChatGPT account.";
    let cases = [
        (1, json!([]), "task_failed"),
        (1, json!(["ERROR: something else"]), "task_failed"),
        (0, json!([refused]), "task_failed"),
        (
            1,
            json!([refused.replace("gpt-6.2-sol", "other-model")]),
            "task_failed",
        ),
        (1, json!([refused]), "model_unavailable"),
    ];
    for (exit_code, stderr_errors, want) in cases {
        let out = ivar()
            .current_dir(&root)
            .args([
                "workflow",
                "select",
                "code_review",
                "--request-json",
                &request,
                "--json",
            ])
            .assert()
            .success();
        let choice: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
        assert_eq!(choice["status"], "selected");
        let terminal = json!({"source":"codex-cli","run_id":"probe",
            "exit_code":exit_code,"stderr_errors":stderr_errors})
        .to_string();
        let out = ivar()
            .current_dir(&root)
            .args([
                "workflow",
                "record",
                choice["attempt_token"].as_str().unwrap(),
                "--terminal-json",
                &terminal,
                "--json",
            ])
            .assert()
            .success();
        let result: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
        assert_eq!(result["outcome"], want);
        if want == "model_unavailable" {
            assert_eq!(result["scope"], "model");
        }
    }
}

fn select_with_writer(
    root: &camino::Utf8Path,
    targets: &[(&str, &str)],
    writer_task: Option<&str>,
) -> serde_json::Value {
    use crate::common::{activate_run, ivar};
    use serde_json::json;
    activate_run(root, "f", "d4444444-4444-4444-8444-444444444444");
    let policy_targets: Vec<_> = targets
        .iter()
        .map(|(provider, model)| json!({"provider":provider,"model":model}))
        .collect();
    let candidates: Vec<_> = targets
        .iter()
        .enumerate()
        .map(|(index, (provider, _))| json!({"index":index,"provider_instance_id":provider}))
        .collect();
    let mut request = json!({
        "policy":{"source":"override","fallback_cooldown_seconds":300,"targets":policy_targets},
        "candidates":candidates,
        "attempted":[]
    });
    if let Some(task) = writer_task {
        request["writer"] = json!({"feature":"f","task":task,"run_id":"d4444444-4444-4444-8444-444444444444","plan_fingerprint":"fixture"});
    }
    let out = ivar()
        .current_dir(root)
        .args([
            "workflow",
            "select",
            "implementation",
            "--request-json",
            &request.to_string(),
            "--json",
        ])
        .assert()
        .success();
    serde_json::from_slice(&out.get_output().stdout).unwrap()
}

#[test]
fn workflow_cooldown_never_selects_an_opencode_writer() {
    use crate::common::{hall_root, ivar};
    use serde_json::json;
    let (_guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    for provider in ["opencode", "codex"] {
        ivar()
            .current_dir(&root)
            .args(["provider", "add", provider])
            .assert()
            .success();
    }
    // The OpenCode writer is unguarded in T3: skipped for the next candidate.
    let both = [("opencode", "opencode/deepseek"), ("codex", "gpt-sol")];
    let chosen = select_with_writer(&root, &both, Some("01-a"));
    assert_eq!(chosen["status"], "selected");
    assert_eq!(chosen["index"], 1);
    assert_eq!(
        chosen["excluded"],
        json!([{"index":0,"reason":"writer_unguarded"}])
    );
    // Nothing left: unavailable, and the reason stays visible.
    let alone = select_with_writer(&root, &both[..1], Some("02-b"));
    assert_eq!(alone["status"], "unavailable");
    assert_eq!(
        alone["excluded"],
        json!([{"index":0,"reason":"writer_unguarded"}])
    );
    // Without a writer (a reviewer or the plan author) OpenCode is fine.
    let reader = select_with_writer(&root, &both, None);
    assert_eq!(reader["status"], "selected");
    assert_eq!(reader["index"], 0);
    assert!(reader.get("excluded").is_none());
}

#[test]
fn workflow_cooldown_reports_the_cooldown_of_an_attempted_candidate() {
    use crate::common::{hall_root, ivar};
    use serde_json::{Value, json};
    let (_guard, root) = hall_root();
    ivar()
        .current_dir(&root)
        .args(["init", "--provider", "codex"])
        .assert()
        .success();
    let select = |attempted: Value| -> Value {
        let request = json!({
            "policy":{"source":"override","fallback_cooldown_seconds":300,
                "targets":[{"provider":"codex","model":"gpt-sol"}]},
            "candidates":[{"index":0,"provider_instance_id":"codex"}],
            "attempted":attempted
        })
        .to_string();
        let out = ivar()
            .current_dir(&root)
            .args([
                "workflow",
                "select",
                "code_review",
                "--request-json",
                &request,
                "--json",
            ])
            .assert()
            .success();
        serde_json::from_slice(&out.get_output().stdout).unwrap()
    };
    let first = select(json!([]));
    let token = first["attempt_token"].as_str().unwrap();
    ivar()
        .current_dir(&root)
        .args([
            "workflow",
            "record",
            token,
            "--outcome",
            "instance_rate_limited",
            "--json",
        ])
        .assert()
        .success();
    let next = select(json!([0]));
    assert_eq!(next["status"], "cooling_down");
    assert!(next["retry_at"].as_u64().is_some());
}
