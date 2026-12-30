use clap::{Args, Subcommand};

use super::feature::LinearCheckArgs;
use crate::action::plan::approve as plan_approve;
use crate::action::plan::lint as plan_lint;
use crate::action::plan::refresh as plan_refresh;
use crate::action::plan::{create as plan_create, show as plan_show};

/// The `ivar plan` surface: the SPDD artifacts, committed per feature, and
/// the approval gates that transition a feature through the SPDD lifecycle.
#[derive(Debug, Subcommand)]
pub enum PlanCommand {
    /// Scaffold a feature's SPDD artifacts (requirements, analysis, plan), or
    /// only the ones named. With a subset, writes what is missing and leaves
    /// what is already there untouched.
    Create(PlanCreateArgs),
    /// List which features have plans, and how complete.
    List,
    /// Print one feature's SPDD artifact.
    Show(PlanShowArgs),
    /// Approve one of a feature's SPDD gates: requirements, analysis, plan.
    /// Requires every gate upstream of it to be either approved or never
    /// written — an artifact that exists still has to be approved, even
    /// though an absent one is skipped — and records a fingerprint of the
    /// artifact's content. The plan fingerprint covers the normalized plan and
    /// its task packets (`tasks/*.md`): adding, removing, renaming or editing a
    /// packet needs a new approval, while checkbox progress does not. Approving
    /// the plan refuses packets that fail the text checks of `ivar plan lint`
    /// (`plan.invalid_packets`); the checks against repository files run only
    /// in `ivar plan lint`.
    Approve(PlanApproveArgs),
    /// Copy a feature planned in Linear again: `requirements.md`,
    /// `analysis.md` and the contract inside each `tasks/*.md`. Prints what
    /// changed; a gate whose file changed needs a new approval. ivar only
    /// reads Linear.
    Refresh(PlanRefreshArgs),
    /// Declare a revision of an approved gate, marking it — and every gate
    /// downstream — as needing revision.
    Invalidate(PlanInvalidateArgs),
    /// Show approval gate status for a plan file. Omits a gate that has no
    /// artifact and was never approved; a gate that was approved and whose
    /// artifact then vanished is still shown, as needs-revision.
    Status(PlanStatusArgs),
    /// Check a feature's task packets (`tasks/*.md`) mechanically before the
    /// plan review: placeholders, Readers without `git grep` output (find the
    /// readers with `graph_explore`, prove them with the grep), a
    /// `**Sketch:**` with no reason, `Modify:` of a missing file, `Create:`
    /// of an existing one, a new test in a file at or above the 20,000-byte
    /// hook limit, and a consumer that does not wait for the producer of an
    /// interface it uses. Exits `0` when the packets are clean and `1` when
    /// any problem is found, one warning with its own code per problem.
    Lint(PlanLintArgs),
}

/// Arguments for `ivar plan lint`.
#[derive(Debug, Args)]
pub struct PlanLintArgs {
    /// The feature whose task packets to check.
    pub feature: Option<String>,
}

/// Arguments for `ivar plan create`.
#[derive(Debug, Args)]
pub struct PlanCreateArgs {
    /// The feature to scaffold plans for.
    pub feature: Option<String>,
    /// Which artifacts to scaffold (`requirements`, `analysis`, `plan`);
    /// scaffolds all three when omitted.
    pub artifacts: Vec<crate::action::plan::Artifact>,
}

/// Arguments for `ivar plan show`.
#[derive(Debug, Args)]
#[command(allow_missing_positional = true)]
pub struct PlanShowArgs {
    /// The feature whose artifact to show.
    pub feature: Option<String>,
    /// Which artifact: `requirements`, `analysis`, or `plan`.
    pub artifact: crate::action::plan::show::Artifact,
}

/// Arguments for `ivar plan approve`.
#[derive(Debug, Args)]
#[command(allow_missing_positional = true)]
pub struct PlanApproveArgs {
    /// The feature whose gate to approve.
    pub feature: Option<String>,
    /// The gate: `requirements`, `analysis`, or `plan`.
    pub gate: String,
    #[command(flatten)]
    pub linear: LinearCheckArgs,
}

/// Arguments for `ivar plan refresh`.
#[derive(Debug, Args)]
pub struct PlanRefreshArgs {
    /// The feature whose copy to refresh.
    pub feature: Option<String>,
    /// Show the difference and write nothing. Exits `1` when there is one.
    #[arg(long, conflicts_with = "analysis")]
    pub check: bool,
    /// The link of the document that holds the analysis. It must be attached
    /// to the issue. Needed once: later refreshes find the same document.
    #[arg(long, value_name = "LINK")]
    pub analysis: Option<String>,
}

/// Arguments for `ivar plan invalidate`.
#[derive(Debug, Args)]
#[command(allow_missing_positional = true)]
pub struct PlanInvalidateArgs {
    /// The feature whose gate to invalidate.
    pub feature: Option<String>,
    /// The gate: `requirements`, `analysis`, or `plan`.
    pub gate: String,
}

/// Arguments for `ivar plan status`.
#[derive(Debug, Args)]
pub struct PlanStatusArgs {
    /// The feature, or a path to a file under its feature directory (e.g. its plan.md).
    #[arg(value_name = "FEATURE|PATH")]
    pub target: Option<String>,
}

impl From<PlanCreateArgs> for plan_create::CreateInput {
    fn from(args: PlanCreateArgs) -> Self {
        let PlanCreateArgs { feature, artifacts } = args;
        Self {
            feature: feature.unwrap_or_default(),
            artifacts,
        }
    }
}

impl From<PlanShowArgs> for plan_show::ShowInput {
    fn from(args: PlanShowArgs) -> Self {
        let PlanShowArgs { feature, artifact } = args;
        Self {
            feature: feature.unwrap_or_default(),
            artifact,
        }
    }
}

impl From<PlanApproveArgs> for plan_approve::ApproveInput {
    fn from(args: PlanApproveArgs) -> Self {
        let PlanApproveArgs {
            feature,
            gate,
            linear: _,
        } = args;
        Self {
            feature: feature.unwrap_or_default(),
            gate,
        }
    }
}

impl From<PlanRefreshArgs> for plan_refresh::RefreshInput {
    fn from(args: PlanRefreshArgs) -> Self {
        let PlanRefreshArgs {
            feature,
            check,
            analysis,
        } = args;
        Self {
            feature: feature.unwrap_or_default(),
            check,
            analysis,
        }
    }
}

impl From<PlanInvalidateArgs> for plan_approve::InvalidateInput {
    fn from(args: PlanInvalidateArgs) -> Self {
        let PlanInvalidateArgs { feature, gate } = args;
        Self {
            feature: feature.unwrap_or_default(),
            gate,
        }
    }
}

impl From<PlanLintArgs> for plan_lint::LintInput {
    fn from(args: PlanLintArgs) -> Self {
        Self {
            feature: args.feature.unwrap_or_default(),
            hall_only: false,
        }
    }
}
