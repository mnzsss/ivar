//! Classify the terminal evidence of an attempt into an [`Outcome`].
//!
//! Only a failure this module can prove is the provider's starts a cooldown;
//! everything else is `task_failed`.

use serde::Deserialize;
use serde_json::Value;

use crate::domain::workflow::Runner;
use crate::error::{Failure, FixAction};
use crate::store::workflow_state::{Attempt, Outcome};

/// The one failure text of a Claude attempt that is known to be a spent quota.
///
/// Captured from a Claude child run through T3 Code on 2026-12-21: the run's
/// `error` activity item carried exactly this text with `textTruncated: false`.
pub(super) const T3_RATE_LIMITS: &[(&str, &str)] = &[(
    "claude-code",
    "Claude API rate limit reached. Try again later.",
)];

/// The stderr line of `codex review` when the account cannot use the model;
/// `{}` is the model id.
///
/// Captured from codex-cli 0.179.0 with `-m no-such-model-xyz review` (exit 1)
/// on a ChatGPT account, and recorded in the model routing reference.
pub(super) const CODEX_MODEL_REFUSED: &str =
    "ERROR: The '{}' model is not supported when using Codex with a ChatGPT account.";

fn nonterminal(status: &str) -> Failure {
    Failure::blocked("workflow.nonterminal_evidence", "the run has not ended")
        .expected("a terminal status: `completed`, `cancelled` or `failed`")
        .actual(status.to_owned())
        .fix(FixAction::safe(
            "workflow.wait_for_terminal",
            "Record again once the run is terminal; the attempt stays open.",
        ))
}

fn bad_evidence(actual: impl Into<String>) -> Failure {
    const SHAPES: &str = "`{status, run_id, error_items}` or \
        `{source: \"codex-cli\", run_id, exit_code, stderr_errors}`";
    Failure::blocked(
        "workflow.invalid_terminal",
        "`--terminal-json` is not usable evidence",
    )
    .expected(SHAPES)
    .actual(actual)
    .fix(FixAction::safe(
        "workflow.fix_terminal",
        "Pass the terminal shape of the runner.",
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct T3Terminal {
    status: String,
    run_id: String,
    #[serde(default)]
    error_items: Vec<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CliTerminal {
    source: String,
    run_id: String,
    exit_code: i64,
    #[serde(default)]
    stderr_errors: Vec<String>,
}

/// What a T3 failure item proves, when it is the one known, complete error of
/// this very run.
pub(super) fn t3_failure(attempt: &Attempt, run_id: &str, items: &[Value]) -> Outcome {
    let proves = |item: &Value| {
        let text = item.get("text").and_then(Value::as_str);
        item.get("type").and_then(Value::as_str) == Some("error")
            && item.get("status").and_then(Value::as_str) == Some("failed")
            && item.get("runId").and_then(Value::as_str) == Some(run_id)
            && item.get("textTruncated").and_then(Value::as_bool) == Some(false)
            && text.is_some_and(|t| T3_RATE_LIMITS.contains(&(attempt.provider(), t)))
    };
    if items.iter().any(proves) {
        Outcome::InstanceRateLimited
    } else {
        Outcome::TaskFailed
    }
}

pub(super) fn classify(attempt: &Attempt, raw: &str) -> Result<Outcome, Failure> {
    let value: Value = serde_json::from_str(raw).map_err(|e| bad_evidence(e.to_string()))?;
    if value.get("source").is_some() {
        let cli: CliTerminal =
            serde_json::from_value(value).map_err(|e| bad_evidence(e.to_string()))?;
        if cli.source != "codex-cli" || cli.run_id.is_empty() {
            return Err(bad_evidence("unknown `source` or empty `run_id`"));
        }
        if attempt.runner() != Runner::CodexCli {
            return Err(bad_evidence(
                "a `codex-cli` terminal for an attempt that ran through the harness",
            ));
        }
        let refused = CODEX_MODEL_REFUSED.replace("{}", attempt.model());
        return Ok(
            match (cli.exit_code, cli.stderr_errors.contains(&refused)) {
                (0, _) if cli.stderr_errors.is_empty() => Outcome::Succeeded,
                (code, true) if code != 0 => Outcome::ModelUnavailable,
                _ => Outcome::TaskFailed,
            },
        );
    }
    if attempt.runner() == Runner::CodexCli {
        return Err(bad_evidence(
            "a T3 terminal for an attempt that ran through `codex-cli`",
        ));
    }
    let t3: T3Terminal = serde_json::from_value(value).map_err(|e| bad_evidence(e.to_string()))?;
    if t3.run_id.is_empty() {
        return Err(bad_evidence("an empty `run_id`"));
    }
    match t3.status.as_str() {
        "completed" => Ok(Outcome::Succeeded),
        "cancelled" => Ok(Outcome::Cancelled),
        "failed" => Ok(t3_failure(attempt, &t3.run_id, &t3.error_items)),
        other => Err(nonterminal(other)),
    }
}
