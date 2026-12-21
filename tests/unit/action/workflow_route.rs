#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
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
