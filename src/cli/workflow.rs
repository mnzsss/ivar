use clap::{Args, Subcommand};

use crate::action::workflow as workflow_action;
use crate::action::workflow_route as route;
use crate::action::workflow_writers as writers;

/// The `ivar workflow` surface: which model each stage of a feature runs on.
#[derive(Debug, Subcommand)]
pub enum WorkflowCommand {
    /// Show the model policy each stage runs on, and where it came from.
    ///
    /// Stages are `plan`, `implementation` and `code_review`. Each lists its
    /// candidates in order. A stage takes its whole list from the first layer
    /// that declares it: this run's `--override-json`, then the `workflow` in
    /// your `.ivar/local.json`, then the hall's `workflow` in `ivar.json`. A
    /// stage no layer declares is `inherit`: the skill keeps its current
    /// behavior. `fallback_cooldown_seconds` resolves the same way and is 300
    /// when none sets it; `fallback_cooldown_source` says which layer did.
    /// With `--feature`, an `--override-json` is also kept with that
    /// feature's active run, next to its Run Receipt, so a coordinator that
    /// resumes the run resolves again with the same `--feature` and gets the
    /// override back (`source: "override"`, plus `override_run_id`). A new run
    /// does not inherit it. Without `--feature`, or with no active run,
    /// the override applies to this call only. Reading only, except for
    /// that kept override.
    Resolve(WorkflowResolveArgs),

    /// Pick the first candidate of a stage that is not cooling down.
    ///
    /// Takes one resolved stage, the candidates the harness can run and the
    /// indices already tried. A candidate whose instance, or whose model on
    /// that instance, failed recently is skipped; the first try after a
    /// cooldown ends is reserved for one caller. Answers `selected` with an
    /// `attempt_token` to report with `ivar workflow record`, `inherit`,
    /// `unavailable`, `cooling_down` with the earliest `retry_at`, or
    /// `writer_busy` when the same feature and task already has a writer,
    /// naming it as `holder_attempt_token` and `holder_run_id`. An index in
    /// `attempted` is never selected again, but its cooldown still counts:
    /// when nothing else can be chosen the answer is `cooling_down`, not
    /// `unavailable`. With a `writer`, a candidate on `opencode` is never
    /// selected: its T3 children run without the hall's guard, so it is
    /// listed under `excluded` as `writer_unguarded`. A `writer` is taken
    /// only from the feature's active run, under the `plan_fingerprint` its
    /// packet was prepared under, and not while a rename of the feature is
    /// unfinished. Never waits; the cooldown covers one provider instance or
    /// one model on it and lives in this hall's `.ivar/workflow/`.
    Select(WorkflowSelectArgs),

    /// Report how a selected attempt ended, and start the cooldown it earned.
    ///
    /// Pass `--outcome` (`succeeded`, `instance_rate_limited`,
    /// `instance_unavailable`, `model_unavailable`, `task_failed` or
    /// `cancelled`), or `--terminal-json` with the terminal evidence of the run
    /// to classify: a T3 `{status, run_id, error_items}` or a `codex-cli`
    /// `{source, run_id, exit_code, stderr_errors}`, which must match the
    /// runner the attempt was selected for. Evidence that is not terminal, or
    /// from the other runner, is refused and the attempt stays open. Reporting twice is safe.
    Record(WorkflowRecordArgs),

    /// List the writer reservations a feature still holds.
    ///
    /// Each row is a task packet whose writer was selected and never
    /// reported: its `task`, the `run_id` of the ivar run that reserved it,
    /// the `attempt_token` that `ivar workflow record` takes, and the
    /// provider, model, instance and runner it was selected for. A
    /// coordinator that resumes a run lists these first and reconciles each
    /// one before it dispatches anything, whatever policy now resolves.
    /// Reading only; nothing is changed.
    Writers(WorkflowWritersArgs),
}

/// Arguments for `ivar workflow writers`.
#[derive(Debug, Args)]
pub struct WorkflowWritersArgs {
    /// The feature whose open writer reservations to list
    pub feature: String,
}

impl From<WorkflowWritersArgs> for writers::WritersInput {
    fn from(args: WorkflowWritersArgs) -> Self {
        let WorkflowWritersArgs { feature } = args;
        Self { feature }
    }
}

/// Arguments for `ivar workflow select`.
#[derive(Debug, Args)]
pub struct WorkflowSelectArgs {
    /// The stage to pick for
    #[arg(value_parser = ["plan", "implementation", "code_review"])]
    pub stage: String,
    /// The request as JSON: `policy` (a resolved stage), `candidates`
    /// (`{index, provider_instance_id}`), `attempted` (indices) and, for a
    /// writer, `writer` (`{feature, task, run_id, plan_fingerprint}`)
    #[arg(long, value_name = "JSON")]
    pub request_json: String,
}

/// Arguments for `ivar workflow record`.
#[derive(Debug, Args)]
pub struct WorkflowRecordArgs {
    /// The `attempt_token` that `ivar workflow select` returned
    pub attempt_token: String,
    /// How the attempt ended
    #[arg(
        long,
        value_name = "OUTCOME",
        conflicts_with = "terminal_json",
        required_unless_present = "terminal_json",
        value_parser = [
            "succeeded",
            "instance_rate_limited",
            "instance_unavailable",
            "model_unavailable",
            "task_failed",
            "cancelled",
        ]
    )]
    pub outcome: Option<String>,
    /// The terminal evidence of the run, as JSON, to classify
    #[arg(long, value_name = "JSON")]
    pub terminal_json: Option<String>,
    /// A reliable time the provider can be tried again, in Unix seconds
    #[arg(long, value_name = "UNIX_SECONDS")]
    pub retry_at: Option<u64>,
}

impl From<WorkflowSelectArgs> for route::SelectInput {
    fn from(args: WorkflowSelectArgs) -> Self {
        let WorkflowSelectArgs {
            stage,
            request_json,
        } = args;
        Self {
            stage,
            request_json,
        }
    }
}

impl From<WorkflowRecordArgs> for route::RecordInput {
    fn from(args: WorkflowRecordArgs) -> Self {
        let WorkflowRecordArgs {
            attempt_token,
            outcome,
            terminal_json,
            retry_at,
        } = args;
        Self {
            token: attempt_token,
            outcome,
            terminal_json,
            retry_at,
        }
    }
}

/// Arguments for `ivar workflow resolve`.
#[derive(Debug, Args)]
pub struct WorkflowResolveArgs {
    /// A workflow policy for this run only, as JSON, shaped like `ivar.json`'s `workflow`
    #[arg(long, value_name = "JSON")]
    pub override_json: Option<String>,
    /// The feature whose run the override belongs to. The override is kept
    /// with that run, and later calls with the same `--feature` apply it
    /// again until the run ends or another run starts
    #[arg(long, value_name = "FEATURE")]
    pub feature: Option<String>,
}

impl From<WorkflowResolveArgs> for workflow_action::ResolveInput {
    fn from(args: WorkflowResolveArgs) -> Self {
        let WorkflowResolveArgs {
            override_json,
            feature,
        } = args;
        Self {
            override_json,
            feature,
        }
    }
}
