#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::store::layout::Layout;
use crate::store::workflow_state::State;

/// An attempt on `provider`/`model`, as `select` would have left it open.
fn attempt(provider: &str, model: &str) -> (State, String) {
    attempt_on(provider, model, Runner::Harness)
}

fn attempt_on(provider: &str, model: &str, runner: Runner) -> (State, String) {
    let mut st = State::default();
    let request = Request {
        stage: "code_review".to_owned(),
        candidates: vec![Candidate {
            index: 0,
            provider: provider.to_owned(),
            model: model.to_owned(),
            instance: "instance".to_owned(),
            runner,
        }],
        attempted: Vec::new(),
        cooldown_seconds: 300,
        writer: None,
    };
    let Selection::Selected { token, .. } = st.select(&request, 1_000) else {
        panic!("a fresh state selects the only candidate");
    };
    (st, token)
}

#[test]
fn the_captured_claude_rate_limit_text_is_the_quota_signal() {
    // Captured from a Claude child run through T3 Code on 2026-12-21.
    let captured = "Claude API rate limit reached. Try again later.";
    assert_eq!(T3_RATE_LIMITS, &[("claude-code", captured)]);
    let (st, token) = attempt("claude-code", "claude-opus-5-5");
    let item = serde_json::json!({
        "type":"error","status":"failed","runId":"child","textTruncated":false,"text":captured
    });
    let failed = |items: &[Value]| t3_failure(st.attempt(&token).unwrap(), "child", items);
    assert_eq!(failed(&[item]), Outcome::InstanceRateLimited);
    assert_eq!(failed(&[]), Outcome::TaskFailed);
}

#[test]
fn the_captured_codex_cli_refusal_line_is_the_model_signal() {
    // Captured from codex-cli 0.179.0 with `-m no-such-model-xyz review`, exit 1.
    assert_eq!(
        CODEX_MODEL_REFUSED.replace("{}", "no-such-model-xyz"),
        "ERROR: The 'no-such-model-xyz' model is not supported when using Codex with a ChatGPT account."
    );
    let (st, token) = attempt_on("codex", "gpt-6.2-sol", Runner::CodexCli);
    let terminal = |stderr: &str| {
        serde_json::json!({
            "source":"codex-cli","run_id":"probe","exit_code":1,"stderr_errors":[stderr]
        })
        .to_string()
    };
    let refused = CODEX_MODEL_REFUSED.replace("{}", "gpt-6.2-sol");
    let attempt = st.attempt(&token).unwrap();
    assert_eq!(
        classify(attempt, &terminal(&refused)).unwrap(),
        Outcome::ModelUnavailable
    );
    assert_eq!(
        classify(attempt, &terminal("ERROR: boom")).unwrap(),
        Outcome::TaskFailed
    );
}

#[test]
fn a_codex_cli_terminal_needs_its_source_and_a_run_id() {
    let (st, token) = attempt_on("codex", "gpt-6.2-sol", Runner::CodexCli);
    let attempt = st.attempt(&token).unwrap();
    for bad in [
        r#"{"source":"other","run_id":"x","exit_code":0}"#,
        r#"{"source":"codex-cli","run_id":"","exit_code":0}"#,
    ] {
        assert_eq!(
            classify(attempt, bad).unwrap_err().code,
            "workflow.invalid_terminal"
        );
    }
}

#[test]
fn a_t3_terminal_needs_a_run_id() {
    let (st, token) = attempt("codex", "gpt-6.2-sol");
    let attempt = st.attempt(&token).unwrap();
    for status in ["completed", "cancelled", "failed"] {
        let bad = format!(r#"{{"status":"{status}","run_id":""}}"#);
        assert_eq!(
            classify(attempt, &bad).unwrap_err().code,
            "workflow.invalid_terminal"
        );
    }
}

#[test]
fn outcome_names_match_their_serialized_form() {
    for outcome in [
        Outcome::Succeeded,
        Outcome::InstanceRateLimited,
        Outcome::InstanceUnavailable,
        Outcome::ModelUnavailable,
        Outcome::TaskFailed,
        Outcome::Cancelled,
    ] {
        assert_eq!(
            serde_json::to_value(outcome).unwrap(),
            Value::String(outcome.as_str().to_owned())
        );
    }
}

#[test]
fn terminal_evidence_must_come_from_the_runner_that_was_selected() {
    let t3 = r#"{"status":"completed","run_id":"child","error_items":[]}"#;
    let cli = r#"{"source":"codex-cli","run_id":"probe","exit_code":0}"#;
    let (st, token) = attempt("codex", "gpt-6.2-sol");
    let harness = st.attempt(&token).unwrap();
    assert_eq!(classify(harness, t3).unwrap(), Outcome::Succeeded);
    assert_eq!(
        classify(harness, cli).unwrap_err().code,
        "workflow.invalid_terminal"
    );

    let (st, token) = attempt_on("codex", "gpt-6.2-sol", Runner::CodexCli);
    let cli_attempt = st.attempt(&token).unwrap();
    assert_eq!(classify(cli_attempt, cli).unwrap(), Outcome::Succeeded);
    assert_eq!(
        classify(cli_attempt, t3).unwrap_err().code,
        "workflow.invalid_terminal"
    );
}

fn live_writer(feature: &str) -> Writer {
    Writer {
        feature: feature.to_owned(),
        task: "01-a".to_owned(),
        run_id: "run-a".to_owned(),
        plan_fingerprint: String::new(),
    }
}

/// `select` reads the live receipt under the run lock and takes the routing
/// lock afterwards; a rename that moved the feature in between must not leave a
/// reservation under the old name.
#[test]
fn a_writer_is_rechecked_against_the_feature_under_its_name_when_the_state_is_held() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root);
    let writer = live_writer("moved-away");
    let err = recheck_writer_run(&layout, &writer, None).unwrap_err();
    assert_eq!(err.code, "workflow.writer_run_superseded");
}

fn write_receipt(layout: &Layout, feature: &str, id: &str, status: &str, fingerprint: &str) {
    let dir = layout
        .root()
        .join(".ivar/features")
        .join(feature)
        .join("execution");
    std::fs::create_dir_all(&dir).unwrap();
    let receipt = serde_json::json!({
        "version": 2, "id": id, "feature": feature, "provenance": "native",
        "status": status, "plan_path": "plan.md", "plan_fingerprint": fingerprint,
        "started_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
    });
    std::fs::write(dir.join("run.json"), receipt.to_string()).unwrap();
}

const RUN: &str = "a1111111-1111-4111-8111-111111111111";

#[test]
fn the_recheck_accepts_the_same_active_run_under_the_same_plan() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root);
    write_receipt(&layout, "checkout", RUN, "active", "v1");
    let writer = Writer {
        run_id: RUN.to_owned(),
        plan_fingerprint: "v1".to_owned(),
        ..live_writer("checkout")
    };
    recheck_writer_run(&layout, &writer, None).unwrap();
}

#[test]
fn the_recheck_refuses_a_run_that_changed_since_it_was_read() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root);
    let writer = Writer {
        run_id: RUN.to_owned(),
        plan_fingerprint: "v1".to_owned(),
        ..live_writer("checkout")
    };
    for (id, status, fingerprint, code) in [
        (RUN, "active", "v2", "workflow.writer_plan_changed"),
        (RUN, "blocked", "v1", "workflow.writer_run_not_active"),
        (RUN, "diverged", "v1", "workflow.writer_run_not_active"),
        (RUN, "interrupted", "v1", "workflow.writer_run_superseded"),
        (
            "b2222222-2222-4222-8222-222222222222",
            "active",
            "v1",
            "workflow.writer_run_superseded",
        ),
    ] {
        write_receipt(&layout, "checkout", id, status, fingerprint);
        let err = recheck_writer_run(&layout, &writer, None).unwrap_err();
        assert_eq!(err.code, code, "{id} {status} {fingerprint}");
    }
}

/// A rename that crashed between moving the feature directory and finishing
/// leaves the old name pointing at the new directory: both names pass the
/// receipt check, and a reservation keyed by either would be lost when the rename
/// finishes or rolls back.
#[test]
fn the_recheck_refuses_a_writer_while_a_rename_of_the_feature_is_pending() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root.clone());
    write_receipt(&layout, "checkout", RUN, "active", "v1");
    let writer = Writer {
        run_id: RUN.to_owned(),
        plan_fingerprint: "v1".to_owned(),
        ..live_writer("checkout")
    };
    recheck_writer_run(&layout, &writer, None).unwrap();
    std::fs::write(root.join(".ivar/features/checkout/.renaming"), "{}").unwrap();
    let err = recheck_writer_run(&layout, &writer, None).unwrap_err();
    assert_eq!(err.code, "workflow.writer_rename_pending");
    std::fs::remove_file(root.join(".ivar/features/checkout/.renaming")).unwrap();
    recheck_writer_run(&layout, &writer, None).unwrap();
}
