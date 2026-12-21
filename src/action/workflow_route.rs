//! `ivar workflow select` and `ivar workflow record` — fallback between the
//! candidates of a stage, and the cooldown that outlives one invocation.
//!
//! `select` takes a resolved stage, the candidates the harness can run and the
//! indices already tried, and answers with the first candidate that is not
//! cooling down. `record` reports how that attempt ended; a failure it can
//! prove is the provider's starts a cooldown every later run sees. Neither
//! sleeps or runs the work: the skill does, and asks again.

use std::fmt;
use std::io;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::domain::workflow::{DEFAULT_COOLDOWN_SECONDS, ModelTarget, Role, Runner};
use crate::error::{Failure, FixAction, Outcome as Done, Report, WriteHuman};
use crate::store::workflow_state::{
    self as state, Attempt, Candidate, Outcome, RecordError, Request, Selection, Skipped, Writer,
};

use super::{Ctx, discover_hall};

const SELECT_SCHEMA: &str = "ivar.workflow.select/1";
const RECORD_SCHEMA: &str = "ivar.workflow.record/1";

/// The one failure text of a Claude attempt that is known to be a spent quota.
///
/// Captured from a Claude child run through T3 Code on 2026-12-21: the run's
/// `error` activity item carried exactly this text with `textTruncated: false`.
const T3_RATE_LIMITS: &[(&str, &str)] = &[(
    "claude-code",
    "Claude API rate limit reached. Try again later.",
)];

/// The stderr line of `codex review` when the account cannot use the model;
/// `{}` is the model id.
///
/// Captured from codex-cli 0.179.0 with `-m no-such-model-xyz review` (exit 1)
/// on a ChatGPT account, and recorded in the model routing reference.
const CODEX_MODEL_REFUSED: &str =
    "ERROR: The '{}' model is not supported when using Codex with a ChatGPT account.";

/// The provider whose T3 children run without the hall's `ivar guard`, so a
/// write it makes is not checked against the feature's promoted worktrees.
const UNGUARDED_WRITER_PROVIDER: &str = "opencode";

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PolicySource {
    Hall,
    Local,
    Override,
    Inherit,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyIn {
    source: PolicySource,
    #[serde(default = "default_cooldown")]
    fallback_cooldown_seconds: u32,
    #[serde(default)]
    targets: Vec<ModelTarget>,
}

const fn default_cooldown() -> u32 {
    DEFAULT_COOLDOWN_SECONDS
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CandidateIn {
    index: usize,
    provider_instance_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectIn {
    policy: PolicyIn,
    #[serde(default)]
    candidates: Vec<CandidateIn>,
    #[serde(default)]
    attempted: Vec<usize>,
    #[serde(default)]
    writer: Option<Writer>,
}

/// Input for `ivar workflow select`.
#[derive(Debug, Clone)]
pub struct SelectInput {
    /// `plan`, `implementation` or `code_review`.
    pub stage: String,
    /// The request, as JSON.
    pub request_json: String,
}

/// Input for `ivar workflow record`.
#[derive(Debug, Clone)]
pub struct RecordInput {
    /// The `attempt_token` `select` returned.
    pub token: String,
    /// The outcome the skill states, as its snake_case name.
    pub outcome: Option<String>,
    /// The terminal evidence to classify, as JSON.
    pub terminal_json: Option<String>,
    /// A reliable retry time from the harness, in Unix seconds.
    pub retry_at: Option<u64>,
}

/// How a `select` ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectStatus {
    /// A candidate was chosen.
    Selected,
    /// The stage is not configured: dispatch as before.
    Inherit,
    /// No candidate is left to try.
    Unavailable,
    /// Every candidate is cooling down.
    CoolingDown,
    /// Another attempt already writes this feature's task.
    WriterBusy,
}

impl SelectStatus {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Selected => "selected",
            Self::Inherit => "inherit",
            Self::Unavailable => "unavailable",
            Self::CoolingDown => "cooling_down",
            Self::WriterBusy => "writer_busy",
        }
    }
}

impl fmt::Display for SelectStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Why `select` refused a candidate before looking at cooldowns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExcludeReason {
    /// The candidate would write, but its provider's T3 children run without
    /// the hall's guard.
    WriterUnguarded,
}

/// A candidate `select` never considered, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Excluded {
    index: usize,
    reason: ExcludeReason,
}

/// What `ivar workflow select` chose.
#[derive(Debug, Clone, Serialize)]
pub struct SelectOutcome {
    schema: &'static str,
    stage: String,
    status: SelectStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider_instance_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    attempt_token: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    probe: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    retry_at: Option<u64>,
    /// With `writer_busy`: the attempt that holds the writer.
    #[serde(skip_serializing_if = "Option::is_none")]
    holder_attempt_token: Option<String>,
    /// With `writer_busy`: the ivar execution run that reserved it.
    #[serde(skip_serializing_if = "Option::is_none")]
    holder_run_id: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    skipped: Vec<Skipped>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    excluded: Vec<Excluded>,
}

impl SelectOutcome {
    fn new(stage: &str, status: SelectStatus) -> Self {
        Self {
            schema: SELECT_SCHEMA,
            stage: stage.to_owned(),
            status,
            index: None,
            provider_instance_id: None,
            attempt_token: None,
            probe: false,
            retry_at: None,
            holder_attempt_token: None,
            holder_run_id: None,
            skipped: Vec::new(),
            excluded: Vec::new(),
        }
    }
}

impl WriteHuman for SelectOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        write!(w, "{}: {}", self.stage, self.status)?;
        if let (Some(index), Some(instance)) = (self.index, &self.provider_instance_id) {
            write!(w, " candidate {} on {instance}", index + 1)?;
        }
        if self.probe {
            write!(w, " (first try after a cooldown)")?;
        }
        if let Some(at) = self.retry_at {
            write!(w, ", retry at {at}")?;
        }
        writeln!(w)?;
        for skip in &self.skipped {
            writeln!(
                w,
                "  candidate {} cooling down until {}",
                skip.index + 1,
                skip.retry_at
            )?;
        }
        for exclusion in &self.excluded {
            let ExcludeReason::WriterUnguarded = exclusion.reason;
            writeln!(
                w,
                "  candidate {} cannot write: its provider runs without the ivar guard",
                exclusion.index + 1
            )?;
        }
        if let (Some(token), Some(run_id)) = (&self.holder_attempt_token, &self.holder_run_id) {
            writeln!(w, "  held by attempt {token} of run {run_id}")?;
        }
        if let Some(token) = &self.attempt_token {
            writeln!(w, "  attempt token: {token}")?;
        }
        Ok(())
    }
}

/// What `ivar workflow record` classified and stored.
#[derive(Debug, Clone, Serialize)]
pub struct RecordOutcome {
    schema: &'static str,
    #[serde(flatten)]
    recorded: state::Recorded,
    /// Set when the attempt had already been reported and nothing changed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    already_recorded: bool,
}

impl WriteHuman for RecordOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        write!(w, "recorded: {}", self.recorded.outcome.as_str())?;
        if let Some(at) = self.recorded.retry_at {
            write!(w, ", cooling down until {at}")?;
        }
        if self.already_recorded {
            write!(w, " (already recorded)")?;
        }
        writeln!(w)
    }
}

fn request_error(what: impl Into<String>, actual: impl Into<String>) -> Failure {
    Failure::blocked("workflow.invalid_request", what)
        .expected("a request with `policy`, `candidates`, `attempted` and optionally `writer`")
        .actual(actual)
        .fix(FixAction::safe(
            "workflow.fix_request",
            "Pass the resolved stage and the candidates the harness can run.",
        ))
}

fn stage_role(stage: &str) -> Option<Role> {
    Role::ALL.into_iter().find(|role| role.key() == stage)
}

/// Chosen from, already tried, refused.
type Split = (Vec<Candidate>, Vec<Candidate>, Vec<Excluded>);

/// The candidates `select` may choose, those already tried, and those refused
/// before cooldowns are looked at.
fn split_candidates(request: &SelectIn) -> Result<Split, Failure> {
    let targets = &request.policy.targets;
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut attempted = Vec::new();
    let mut excluded = Vec::new();
    for c in &request.candidates {
        let target = targets.get(c.index).ok_or_else(|| {
            request_error(
                "a candidate names a target the policy lacks",
                c.index.to_string(),
            )
        })?;
        if c.provider_instance_id.is_empty()
            || candidates.iter().any(|k: &Candidate| k.index == c.index)
        {
            return Err(request_error(
                "a candidate is empty or repeated",
                c.index.to_string(),
            ));
        }
        let candidate = Candidate {
            index: c.index,
            provider: target.provider.clone(),
            model: target.model.clone(),
            instance: c.provider_instance_id.clone(),
            runner: target.runner.unwrap_or(Runner::Harness),
        };
        if request.attempted.contains(&c.index) {
            attempted.push(candidate);
        } else if request.writer.is_some() && target.provider == UNGUARDED_WRITER_PROVIDER {
            excluded.push(Excluded {
                index: c.index,
                reason: ExcludeReason::WriterUnguarded,
            });
        } else {
            candidates.push(candidate);
        }
    }
    Ok((candidates, attempted, excluded))
}

/// Pick the first candidate of a stage that is not cooling down.
pub fn select(ctx: &Ctx, input: &SelectInput) -> Done<SelectOutcome> {
    let layout = discover_hall(ctx)?;
    if stage_role(&input.stage).is_none() {
        return Err(request_error("unknown stage", input.stage.clone()));
    }
    let request: SelectIn = serde_json::from_str(&input.request_json)
        .map_err(|e| request_error("`--request-json` is not a select request", e.to_string()))?;
    let targets = &request.policy.targets;
    if request.policy.fallback_cooldown_seconds == 0 {
        return Err(request_error("the cooldown must be positive", "0"));
    }
    if matches!(request.policy.source, PolicySource::Inherit) {
        return Ok(Report::new(SelectOutcome::new(
            &input.stage,
            SelectStatus::Inherit,
        )));
    }
    if targets.is_empty() {
        return Err(request_error("the stage lists no targets", "[]"));
    }
    let writer_ok = |w: &Writer| {
        ![&w.feature, &w.task, &w.run_id]
            .iter()
            .any(|s| s.is_empty())
    };
    if request.writer.as_ref().is_some_and(|w| !writer_ok(w)) {
        return Err(request_error(
            "`writer` needs a feature, a task and a run_id",
            "empty field",
        ));
    }
    let (mut candidates, attempted, mut excluded) = split_candidates(&request)?;
    candidates.sort_by_key(|c| c.index);
    excluded.sort_by_key(|e| e.index);
    let route = Request {
        stage: input.stage.clone(),
        candidates,
        attempted,
        cooldown_seconds: request.policy.fallback_cooldown_seconds,
        writer: request.writer,
    };
    let selection = state::transact(&layout, |st, now| Ok(st.select(&route, now)))?;
    let mut out = SelectOutcome::new(&input.stage, SelectStatus::Unavailable);
    out.excluded = excluded;
    match selection {
        Selection::Selected {
            index,
            instance,
            token,
            probe,
            skipped,
        } => {
            out.status = SelectStatus::Selected;
            out.index = Some(index);
            out.provider_instance_id = Some(instance);
            out.attempt_token = Some(token);
            out.probe = probe;
            out.skipped = skipped;
        }
        Selection::CoolingDown { retry_at, skipped } => {
            out.status = SelectStatus::CoolingDown;
            out.retry_at = Some(retry_at);
            out.skipped = skipped;
        }
        Selection::WriterBusy { token, run_id } => {
            out.status = SelectStatus::WriterBusy;
            out.holder_attempt_token = Some(token);
            out.holder_run_id = Some(run_id);
        }
        Selection::Unavailable => {}
    }
    Ok(Report::new(out))
}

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
fn t3_failure(attempt: &Attempt, run_id: &str, items: &[Value]) -> Outcome {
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

fn classify(attempt: &Attempt, raw: &str) -> Result<Outcome, Failure> {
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
    match t3.status.as_str() {
        "completed" => Ok(Outcome::Succeeded),
        "cancelled" => Ok(Outcome::Cancelled),
        "failed" => Ok(t3_failure(attempt, &t3.run_id, &t3.error_items)),
        other => Err(nonterminal(other)),
    }
}

/// Report how an attempt ended and start the cooldown it earned.
pub fn record(ctx: &Ctx, input: &RecordInput) -> Done<RecordOutcome> {
    let layout = discover_hall(ctx)?;
    let stated = match (&input.outcome, &input.terminal_json) {
        (Some(_), Some(_)) | (None, None) => {
            return Err(request_error(
                "pass exactly one of `--outcome` and `--terminal-json`",
                "both or neither",
            ));
        }
        (Some(name), None) => Some(
            serde_json::from_value::<Outcome>(Value::String(name.clone()))
                .map_err(|_| request_error("unknown outcome", name.clone()))?,
        ),
        (None, Some(_)) => None,
    };
    let unknown = || {
        Failure::blocked(
            "workflow.unknown_attempt",
            "no open or recent attempt has this token",
        )
        .expected("the `attempt_token` of a recent `ivar workflow select`")
        .actual(input.token.clone())
        .fix(FixAction::safe(
            "workflow.reselect",
            "Select again; an attempt is forgotten a day after it ended or went quiet.",
        ))
    };
    let (recorded, already_recorded) = state::transact(&layout, |st, now| {
        let attempt = st.attempt(&input.token).ok_or_else(unknown)?;
        let outcome = match (stated, &input.terminal_json) {
            (Some(outcome), _) => outcome,
            (None, Some(raw)) => classify(attempt, raw)?,
            (None, None) => return Err(unknown()),
        };
        st.record(&input.token, outcome, input.retry_at, now)
            .map_err(|e| match e {
                RecordError::UnknownAttempt => unknown(),
            })
    })?;
    Ok(Report::new(RecordOutcome {
        schema: RECORD_SCHEMA,
        recorded,
        already_recorded,
    }))
}

#[cfg(test)]
#[path = "../../tests/unit/action/workflow_route.rs"]
mod tests;
