use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::status::RunOutcome;
use crate::error::{Failure, FixAction};

/// One way a report contradicts a `succeeded` outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportInconsistency {
    /// No task is `completed`.
    NoCompletedTask,
    /// No verification is `passed`.
    NoPassedCheck,
    /// A task is `failed`.
    FailedTask,
    /// A task is `blocked`.
    BlockedTask,
    /// An agent role is `failed`.
    FailedAgent,
    /// An agent role is `blocked`.
    BlockedAgent,
    /// A verification is `failed`.
    FailedCheck,
    /// `blockers` has an entry.
    OpenBlocker,
}

impl ReportInconsistency {
    /// Stable machine-readable code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::NoCompletedTask => "no_completed_task",
            Self::NoPassedCheck => "no_passed_check",
            Self::FailedTask => "failed_task",
            Self::BlockedTask => "blocked_task",
            Self::FailedAgent => "failed_agent",
            Self::BlockedAgent => "blocked_agent",
            Self::FailedCheck => "failed_check",
            Self::OpenBlocker => "open_blocker",
        }
    }
}

/// One task the coordinator's subagents carried out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskResult {
    /// What the task was.
    pub title: String,
    /// How it ended.
    pub status: TaskStatus,
    /// What it produced, in one or two sentences.
    pub result: String,
    /// The context the task's agent received, as source ids only (the
    /// packet's `**Context:**` ids), never their text or a transcript. A
    /// handoff is data: it never carries policy or changes a global rule, and
    /// the closed shape of this struct leaves no field that could.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context: Vec<String>,
    /// The revision the work landed at, so a consumer reads it without the
    /// transcript.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// What the agent needs and may not take: a resource to request or a
    /// blocker. An agent asks here; it never widens its own scope.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_questions: Vec<String>,
    /// The id the harness gave the subagent, or `unknown` when it gave none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
}

/// Whether `id` reads as a context source id (`<kind>:<path>`) and not as
/// prose: one token, no whitespace.
fn is_source_id(id: &str) -> bool {
    id.len() <= 256
        && !id.contains(char::is_whitespace)
        && id
            .split_once(':')
            .is_some_and(|(kind, rest)| !kind.is_empty() && !rest.is_empty())
}

/// How one reported task ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    /// Finished, with its work landed.
    Completed,
    /// Attempted and did not land.
    Failed,
    /// Deliberately not attempted.
    Skipped,
    /// Stopped on a question a human must answer.
    Blocked,
}

/// One verification the coordinator ran.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VerificationCheck {
    /// What was run — a command line, or the name of the check.
    pub command: String,
    /// How it ended.
    pub status: CheckStatus,
    /// What it said, condensed. Never raw output.
    pub summary: String,
}

/// How one verification ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    /// Ran and passed.
    Passed,
    /// Ran and failed.
    Failed,
    /// Not run.
    Skipped,
}

/// One native subagent, described in provider-neutral terms.
///
/// A *role* and a *status*, never a native child id: the identifier is
/// provider-specific, unstable, and worthless to anyone reading the receipt
/// later, which is exactly the coupling this feature removes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentRole {
    /// What the subagent was asked to be — "reviewer", "test-writer".
    pub role: String,
    /// How its work ended.
    pub status: TaskStatus,
}

/// The coordinator's structured account of a run, supplied to `finish`.
///
/// Closed by `deny_unknown_fields`, which is load-bearing rather than tidy:
/// it is what stops a provider envelope, a transcript excerpt, or a native
/// session id from being smuggled in as an extra key and quietly becoming
/// ivar domain state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CoordinatorReport {
    /// What happened, in prose. Required and non-blank.
    pub summary: String,
    /// What was done. At least one entry.
    pub tasks: Vec<TaskResult>,
    /// What was checked. At least one entry — a run that verified nothing has
    /// not finished, it has stopped.
    pub verification: Vec<VerificationCheck>,
    /// The subagents that ran, if the coordinator chose to describe them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<AgentRole>,
    /// Where the run departed from the approved plan.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deviations: Vec<String>,
    /// What stopped the run, when the outcome is blocked or failed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blockers: Vec<String>,
    /// Isolatable work deliberately left for a child feature.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub follow_ups: Vec<String>,
}

impl CoordinatorReport {
    /// The contradictions between this report and `outcome`.
    ///
    /// Only `succeeded` demands coherence; `failed` and `blocked` accept
    /// failing rows. Every row counts on its own: rows are never grouped by
    /// title or command. Free text is not evaluated.
    #[must_use]
    pub fn consistency(&self, outcome: RunOutcome) -> Vec<ReportInconsistency> {
        if outcome != RunOutcome::Succeeded {
            return Vec::new();
        }
        let task = |s: TaskStatus| self.tasks.iter().any(|t| t.status == s);
        let agent = |s: TaskStatus| self.agents.iter().any(|a| a.status == s);
        let check = |s: CheckStatus| self.verification.iter().any(|c| c.status == s);
        [
            (
                !task(TaskStatus::Completed),
                ReportInconsistency::NoCompletedTask,
            ),
            (
                !check(CheckStatus::Passed),
                ReportInconsistency::NoPassedCheck,
            ),
            (task(TaskStatus::Failed), ReportInconsistency::FailedTask),
            (task(TaskStatus::Blocked), ReportInconsistency::BlockedTask),
            (agent(TaskStatus::Failed), ReportInconsistency::FailedAgent),
            (
                agent(TaskStatus::Blocked),
                ReportInconsistency::BlockedAgent,
            ),
            (check(CheckStatus::Failed), ReportInconsistency::FailedCheck),
            (!self.blockers.is_empty(), ReportInconsistency::OpenBlocker),
        ]
        .into_iter()
        .filter_map(|(hit, why)| hit.then_some(why))
        .collect()
    }

    /// Refuse a report that cannot serve as evidence.
    ///
    /// The three rules are the ones a coordinator gets wrong when it is
    /// hurrying: an empty summary, no tasks, and no verification. Each is a
    /// separate refusal because "your report is invalid" is not an actionable
    /// sentence.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the summary is blank, no tasks are listed, or
    /// no verification checks are recorded.
    pub fn validate(&self) -> Result<(), Failure> {
        if self.summary.trim().is_empty() {
            return Err(Failure::blocked(
                "execute.report_summary_blank",
                "the coordinator report has no summary",
            )
            .fix(FixAction::safe(
                "execute.report_summary",
                "Set `summary` to a sentence describing what the run did.",
            )));
        }
        if self.tasks.is_empty() {
            return Err(Failure::blocked(
                "execute.report_no_tasks",
                "the coordinator report lists no tasks",
            )
            .fix(FixAction::safe(
                "execute.report_tasks",
                "Add at least one entry to `tasks` with a title, status, and result.",
            )));
        }
        if self.verification.is_empty() {
            return Err(Failure::blocked(
                "execute.report_no_verification",
                "the coordinator report lists no verification",
            )
            .fix(FixAction::safe(
                "execute.report_verification",
                "Add at least one entry to `verification` — the command run, its status, \
                 and what it said.",
            )));
        }
        for task in &self.tasks {
            if let Some(id) = task.context.iter().find(|id| !is_source_id(id)) {
                return Err(Failure::blocked(
                    "execute.report_context_not_ids",
                    format!(
                        "`context` of task `{}` holds `{id}`, which is not a source id",
                        task.title
                    ),
                )
                .fix(FixAction::safe(
                    "execute.report_context",
                    "List only source ids such as `memory:gotcha/x` in `context`; put \
                     questions in `open_questions`.",
                )));
            }
            if task.open_questions.iter().any(|q| q.trim().is_empty())
                || task
                    .agent_id
                    .as_deref()
                    .is_some_and(|id| id != "unknown" && !is_plain_id(id))
            {
                return Err(Failure::blocked(
                    "execute.report_handoff_invalid",
                    format!(
                        "task `{}` has a blank open question or an invalid `agent_id`",
                        task.title
                    ),
                )
                .fix(FixAction::safe(
                    "execute.report_handoff",
                    "Drop blank `open_questions`; set `agent_id` to the harness id or `unknown`.",
                )));
            }
        }
        Ok(())
    }
}

fn is_plain_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}
