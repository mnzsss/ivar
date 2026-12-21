use clap::{Args, Subcommand};

use crate::action::workflow as workflow_action;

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
    /// when none sets it. Reading only; nothing is changed.
    Resolve(WorkflowResolveArgs),
}

/// Arguments for `ivar workflow resolve`.
#[derive(Debug, Args)]
pub struct WorkflowResolveArgs {
    /// A workflow policy for this run only, as JSON, shaped like `ivar.json`'s `workflow`
    #[arg(long, value_name = "JSON")]
    pub override_json: Option<String>,
}

impl From<WorkflowResolveArgs> for workflow_action::ResolveInput {
    fn from(args: WorkflowResolveArgs) -> Self {
        let WorkflowResolveArgs { override_json } = args;
        Self { override_json }
    }
}
