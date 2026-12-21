//! The root command surface.
//!
//! Every verb converts its args into an `action` input; `app::run` dispatches.

use camino::Utf8PathBuf;
use clap::{Args, Parser, Subcommand, ValueEnum};

#[cfg(test)]
use crate::action::feature::deliver;
use crate::action::hall::{DoctorInput, InitInput};
#[cfg(test)]
use crate::action::repo::create as repo_create;
#[cfg(test)]
use crate::action::repo::view as repo_view;
use crate::action::session::guard_cmd;
use crate::action::sync::SyncInput;
use crate::action::upgrade::command::UpgradeInput;
use crate::error::Failure;
/// Help and usage-error styles. The same roles the failure layout uses, so
/// `--help` and `error:` read as one product. Whether they are emitted is
/// decided per stream in `app::run::parse`, never by clap.
pub const STYLES: clap::builder::Styles = clap::builder::Styles::styled()
    .header(crate::error::HEADER)
    .usage(crate::error::HEADER)
    .literal(crate::error::COMMAND)
    .placeholder(crate::error::MUTED)
    .valid(crate::error::COMMAND)
    .invalid(crate::error::DANGER)
    .error(crate::error::DANGER);
/// Multi-repo worktrees for coding agents: one feature across repos, on one
/// branch, one PR per repo.
#[derive(Debug, Parser)]
#[command(version = env!("IVAR_BUILD_VERSION"), about, long_about = None, styles = STYLES)]
pub struct Cli {
    /// Emit machine-readable output.
    ///
    /// Prints exactly the value the command computed. The human-readable text
    /// is a rendering of that same value, so the two can never tell you
    /// different things — script against this.
    #[arg(long, global = true)]
    pub json: bool,

    /// Output token-optimized compact pipe-delimited records with schema header.
    ///
    /// Only `ivar graph` verbs support it; any other verb refuses it with a
    /// usage error (exit 2) rather than printing the human output.
    #[arg(long, global = true)]
    pub compact: bool,

    /// When to colour output.
    ///
    /// `auto` follows `NO_COLOR`, then `FORCE_COLOR`, then whether the stream
    /// is a terminal — a pipe or a redirect gets none. `always` and `never`
    /// override all of that. Only labels are ever coloured; values never are,
    /// so `--json` is unaffected either way.
    #[arg(long = "color", global = true, value_enum, default_value_t = ColorMode::Auto)]
    pub color: ColorMode,

    /// Run as if `ivar` was started in `<dir>`.
    ///
    /// Applied before the hall or session is looked up, so every verb sees
    /// `<dir>` as its working directory — like `git -C`. Repeated `-C` options
    /// compose: each relative one is resolved against the one before it.
    #[arg(
        short = 'C',
        value_name = "dir",
        global = true,
        action = clap::ArgAction::Append,
        value_hint = clap::ValueHint::DirPath
    )]
    pub chdir: Vec<std::path::PathBuf>,

    #[command(subcommand)]
    pub command: Command,
}

/// The root verbs. See the module doc comment for which ones do anything in
/// this slice.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Create a hall: `ivar.json`, `.ivar/`, and the hall's `.gitignore`
    /// lines.
    Init(InitArgs),
    /// Bring the local hall in line with `ivar.json`: clone missing repos,
    /// materialise harness config, run setup scripts.
    Sync(SyncArgs),
    /// Report hall health.
    Status,
    /// Diagnose problems and suggest fixes.
    ///
    /// Each orphan worktree is classified: safe to remove (clean, nothing
    /// unpushed, its work already on the default branch) or needing a look.
    /// A hall whose sync is stuck (diverged from its upstream, a merge, rebase
    /// or cherry-pick stopped, commits not pushed) is reported too, from git,
    /// with no network.
    ///
    /// Every finding has a severity: error, warning or info. Exit 1 when
    /// there is any error (with `--strict`, any warning too); exit 0 when
    /// there are only warnings or info. `--json` prints the `ivar.doctor/1`
    /// schema and keeps every finding whatever the exit code. Each code, its
    /// severity and how to suppress it: https://ivar.run/docs/reference/context#doctor-codes-context
    Doctor(DoctorArgs),
    /// Reconcile stale state (interactive; asks before deleting).
    Cleanup,
    /// Advance `ivar.json`'s schema version (interactive; shows the change,
    /// then asks).
    ///
    /// Only ever needed after upgrading `ivar` to a build whose format is
    /// newer than the one your hall was written with. Local state migrates
    /// itself; `ivar.json` is committed, so advancing it is a decision you
    /// make and then commit. `--rollback` undoes the last migration while
    /// nothing in the file needs it.
    Migrate(MigrateArgs),
    /// Commit and push what is pending.
    #[command(subcommand)]
    Hall(HallCommand),
    /// Manage repos.
    #[command(subcommand)]
    Repo(RepoCommand),
    /// Manage features.
    #[command(subcommand)]
    Feature(FeatureCommand),
    /// Manage sessions.
    #[command(subcommand)]
    Session(SessionCommand),
    /// Manage providers.
    #[command(subcommand)]
    Provider(ProviderCommand),
    /// Show which model each stage runs on.
    #[command(subcommand)]
    Workflow(WorkflowCommand),
    /// Manage discovery docs: a unit of work's working brief.
    #[command(subcommand)]
    Discovery(DiscoveryCommand),
    /// Manage SPDD plans.
    #[command(subcommand)]
    Plan(PlanCommand),
    /// Review a feature's local changes.
    #[command(subcommand)]
    Review(ReviewCommand),
    /// Manage skills.
    #[command(subcommand)]
    Skill(SkillCommand),
    /// List the hall's scripts, and approve or check their content.
    #[command(subcommand)]
    Script(ScriptCommand),
    /// Authenticate the hall's declared MCP servers.
    #[command(subcommand)]
    Mcp(McpCommand),
    /// Query and index the codebase dependency graph.
    #[command(subcommand)]
    Graph(super::graph::GraphCommand),
    /// Inspect, query and maintain the hall memory: pages, handoffs and the session hooks.
    #[command(subcommand)]
    Memory(super::memory::MemoryCommand),
    /// Record bugs, proposals, and submit issues.
    #[command(subcommand)]
    Feedback(super::feedback::FeedbackCommand),
    /// Find the requests users keep repeating, as candidates to automate.
    #[command(subcommand)]
    Automation(super::automation::AutomationCommand),
    /// Schedule and run unattended agents in containers.
    #[command(subcommand)]
    Agent(super::agent::AgentCommand),
    /// Inspect the context agents receive: what it is and what it costs.
    #[command(subcommand)]
    Context(super::context::ContextCommand),
    /// Guard: evaluate a tool request against the session's writable set.
    Guard(GuardArgs),
    /// Upgrade ivar through the channel that installed it.
    ///
    /// Runs the installer again for an installer install and
    /// `cargo install ivar --locked` for a cargo install, printing the
    /// command first. A package-manager or unrecognised install gets the
    /// command to run instead. Nothing runs when this is already the latest
    /// release.
    Upgrade(UpgradeArgs),
    /// Internal: the update offer chat agents read. Never installs.
    #[command(hide = true, subcommand)]
    UpgradeNotice(UpgradeNoticeCommand),
    /// Answer git's credential helper protocol on stdin. Registered as
    /// `credential.https://github.com.helper = !ivar git-credential` so a
    /// token never lands in `.git/config`.
    #[command(hide = true)]
    GitCredential(GitCredentialArgs),
}

/// Internal `ivar upgrade-notice` verbs.
#[derive(Debug, Subcommand)]
pub enum UpgradeNoticeCommand {
    /// Report whether a newer release should be offered.
    Check,
    /// Postpone the offer for this version by 24 hours.
    Later {
        /// The offered version, `X.Y.Z`.
        #[arg(value_parser = crate::action::upgrade::chat::canonical_argument)]
        version: String,
    },
    /// Stop offering this version.
    Ignore {
        /// The offered version, `X.Y.Z`.
        #[arg(value_parser = crate::action::upgrade::chat::canonical_argument)]
        version: String,
    },
}

impl From<UpgradeNoticeCommand> for crate::action::upgrade::chat::Input {
    fn from(cmd: UpgradeNoticeCommand) -> Self {
        match cmd {
            UpgradeNoticeCommand::Check => Self::Check,
            UpgradeNoticeCommand::Later { version } => Self::Later { version },
            UpgradeNoticeCommand::Ignore { version } => Self::Ignore { version },
        }
    }
}

/// Options for `ivar upgrade`.
#[derive(Debug, Args)]
pub struct UpgradeArgs {
    /// Only report the current and latest version; install nothing.
    #[arg(long)]
    pub check: bool,
}

impl From<UpgradeArgs> for UpgradeInput {
    fn from(args: UpgradeArgs) -> Self {
        let UpgradeArgs { check } = args;
        Self { check }
    }
}

/// The operation git appends when it invokes a credential helper.
#[derive(Debug, Args)]
pub struct GitCredentialArgs {
    /// What git is asking for: `get`, `store`, or `erase`.
    ///
    /// A free string rather than a value enum on purpose. gitcredentials(7)
    /// requires a helper to *ignore* an operation it does not implement, and a
    /// helper cannot ignore what clap rejected before it ran — a git release
    /// that names a new operation would otherwise print a usage error in the
    /// middle of every push. Optional for the same reason a bare invocation is
    /// read as `get`: only a human runs this without an operation.
    #[arg(value_name = "OPERATION")]
    pub operation: Option<String>,
}

/// Arguments for `ivar guard`.
#[derive(Debug, Args)]
pub struct GuardArgs {
    /// The provider whose hook protocol to use for output shaping.
    #[arg(long)]
    pub provider: String,
    /// Claude Code hook entry index: return that slice of the repository
    /// instructions and no decision. Written into settings.json by ivar.
    #[arg(long, hide = true)]
    pub slice: Option<usize>,
}

impl TryFrom<GuardArgs> for guard_cmd::GuardInput {
    type Error = crate::error::Failure;

    fn try_from(args: GuardArgs) -> Result<Self, Self::Error> {
        let provider = args.provider.parse().map_err(|e| {
            Failure::blocked(
                "guard.invalid_provider",
                format!("unknown provider `{}`: {e}", args.provider),
            )
        })?;
        guard_cmd::GuardInput::new(provider, args.slice)
    }
}

#[path = "discovery.rs"]
mod discovery;
#[path = "feature/mod.rs"]
mod feature;
#[path = "hall.rs"]
mod hall;
#[path = "mcp.rs"]
mod mcp;
#[path = "plan.rs"]
mod plan;
#[path = "provider.rs"]
mod provider;
#[path = "repo.rs"]
mod repo;
#[path = "review.rs"]
mod review;
#[path = "script.rs"]
mod script;
#[path = "session.rs"]
mod session;
#[path = "skill.rs"]
mod skill;
#[path = "workflow.rs"]
mod workflow;

pub use discovery::{
    DiscoveryAmendArgs, DiscoveryArgs, DiscoveryCloseArgs, DiscoveryCommand, DiscoveryCreateArgs,
    DiscoveryListArgs, DiscoveryShowArgs,
};
pub use feature::{
    ExecuteAcceptRevisionArgs, ExecuteCheckpointArgs, ExecuteCommand, ExecuteFinishArgs,
    ExecuteInterruptArgs, ExecutePauseArgs, ExecuteStartArgs, ExecuteStatusArgs,
    FeatureCleanupArgs, FeatureCloseArgs, FeatureCommand, FeatureCreateArgs, FeatureDeleteArgs,
    FeatureDeliverArgs, FeatureDemoteArgs, FeatureIntegrateArgs, FeatureListArgs,
    FeaturePromoteArgs, FeaturePullArgs, FeaturePushArgs, FeatureRebaseArgs, FeatureRenameArgs,
    FeatureReparentArgs, FeatureStatusArgs, FeatureViewArgs, FeatureWorkspaceArgs,
};
pub use hall::HallCommand;
pub use mcp::{
    McpAddArgs, McpAuthArgs, McpCommand, McpEditArgs, McpProxyArgs, McpRemoveArgs, McpStatusArgs,
};
pub use plan::{
    PlanApproveArgs, PlanCommand, PlanCreateArgs, PlanInvalidateArgs, PlanShowArgs, PlanStatusArgs,
};
pub use provider::{ProviderAddArgs, ProviderCommand, ProviderDefaultArgs, ProviderRemoveArgs};
pub use repo::{
    RepoAddArgs, RepoCommand, RepoCreateArgs, RepoPullArgs, RepoRemoveArgs, RepoSetupArgs,
    RepoUpstreamArgs, RepoViewArgs,
};
pub use review::{
    CommentAddArgs, CommentCommand, CommentListArgs, CommentResolveArgs, CommentStatusArg,
    ReviewCommand,
};
pub use script::ScriptCommand;
pub use session::{
    SessionCommand, SessionConnectArgs, SessionConvertArgs, SessionEnvArgs, SessionRelayArgs,
    SessionSandboxArgs, SessionStartArgs, SessionStopArgs,
};
pub use skill::{
    SkillAddArgs, SkillCommand, SkillCreateArgs, SkillDetachArgs, SkillRemoveArgs, SkillToggleArgs,
    SkillUpdateArgs,
};
pub use workflow::{WorkflowCommand, WorkflowResolveArgs};

/// Arguments for `ivar init`.
///
/// `name` and `provider` stay plain strings here — validating them into
/// `HallName` / `Provider` needs `domain`, which `cli` may not import (see
/// layering table in `tests/static_checks/architecture.rs`). That validation is
/// `action::hall::init`'s job; this type only carries what clap parsed.
#[derive(Debug, Args)]
pub struct InitArgs {
    /// Directory to create the hall in. Defaults to the current directory.
    #[arg(default_value = ".")]
    pub path: Utf8PathBuf,

    /// The hall's name. Defaults to the target directory's name.
    #[arg(long)]
    pub name: Option<String>,

    /// The provider to record as the hall's sole available (and default)
    /// provider. Defaults to `claude-code`.
    #[arg(long)]
    pub provider: Option<String>,

    /// Run `git init -b main` in the hall root if it is not already inside a
    /// git repository.
    #[arg(long)]
    pub git: bool,

    /// Add an `origin` remote with this URL; implies `--git`. An existing
    /// `origin` with a different URL is refused, never overwritten.
    #[arg(long, value_name = "URL")]
    pub origin: Option<String>,
}

/// Arguments for `ivar sync`.
///
/// No path argument: `sync` acts on the hall the current directory is inside,
/// found by walking up the way `git` finds `.git`. A `--path` would be a second
/// answer to "which hall?" and the first one is already the one people expect.
#[derive(Debug, Args)]
pub struct SyncArgs {
    /// Run every repo's setup script even if it has already run for this
    /// version of the script. For when a script's effect was undone outside
    /// `ivar` — a deleted `node_modules`, a dropped database.
    #[arg(long)]
    pub force_setup: bool,
}

/// Options of `ivar migrate`.
#[derive(Debug, Args)]
pub struct MigrateArgs {
    /// Take `ivar.json` back one schema version instead of forward. Refused,
    /// naming them, while the file uses settings the older version lacks.
    #[arg(long)]
    pub rollback: bool,
}

/// Options of `ivar doctor`. With none, it reads the hall and reaches no
/// network.
#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Ask GitHub, through `gh`, whether each orphan branch's pull request
    /// merged or closed.
    ///
    /// A network call, so only on request. Without `gh`, or offline, the
    /// classification falls back to comparing the branch's files with the
    /// default branch locally.
    #[arg(long)]
    pub github: bool,

    /// Remove the orphan worktrees classified safe, and only those.
    ///
    /// Never touches a worktree with uncommitted changes, with commits not
    /// pushed to its upstream, or whose work is not already integrated.
    #[arg(long)]
    pub fix: bool,

    /// Exit 1 on a warning too, not only on an error.
    ///
    /// Without it, `ivar doctor` exits 1 when it finds an error and 0 when it
    /// finds only warnings or info.
    #[arg(long)]
    pub strict: bool,

    /// Report what changed since an earlier run: `last`, a run id, or a date
    /// (`YYYY-MM-DD`).
    ///
    /// Each finding is resolved, persistent, new, or not evaluable (its check
    /// did not run this time). With `--strict`, only new warnings fail; errors
    /// always do. A run is recorded in `memory.db` and kept 90 days.
    #[arg(long, value_name = "RUN|DATE|last")]
    pub since: Option<String>,

    /// Ask your own agent for findings that need judgement: contradictions
    /// (`context.conflict`), rules scoped too broadly (`context.scope_too_broad`)
    /// and knowledge that a later decision supersedes (`context.stale_semantic`).
    ///
    /// Your consent to send the hall's canonical instruction files, skills and
    /// decision, gotcha and procedure pages, with its policy regions as
    /// read-only input, to the agent you configured, through `ivar agent run`
    /// with the `ivar-audit-context-rules` skill. Nothing else leaves the machine. Its
    /// findings are hypotheses with a confidence, never above a warning, and
    /// nothing is changed: proposals are saved for `ivar context optimize`.
    /// Results are cached by source hash in `.ivar/context/semantic-cache.json`.
    /// Without a usable agent, a timeout or an invalid response it prints
    /// `semantic analysis unavailable: <reason>` and the exit code does not
    /// change.
    #[arg(long)]
    pub semantic: bool,
}

// -- args → input ------------------------------------------------------------
//
// Every conversion below **destructures its args struct exhaustively**. That is
// the whole point of writing them out rather than reaching for `args.field`:
// adding a flag to a `*Args` struct and forgetting to forward it stops being a
// flag the parser advertises and the action never sees, and becomes a compile
// error naming the field.
//
// The direction Rust already covers is the other one — an `*Input` field the
// CLI does not supply cannot be constructed at all. The direction it does not
// cover is a declared arg nobody reads, and that is the one that ships help
// text promising a flag that does nothing. Hence the `let Xxx { .. } = args;`
// line in each impl. Do not replace it with field access.
//
// No validation happens here, and none may: turning a `String` into a
// `FeatureName` needs `domain`, which `cli` must not import (see
// the layering table in `tests/static_checks/architecture.rs`). These are shape conversions only.

impl From<InitArgs> for InitInput {
    fn from(args: InitArgs) -> Self {
        let InitArgs {
            path,
            name,
            provider,
            git,
            origin,
        } = args;
        Self {
            path,
            name,
            provider,
            git,
            origin,
        }
    }
}

impl From<SyncArgs> for SyncInput {
    fn from(args: SyncArgs) -> Self {
        let SyncArgs { force_setup } = args;
        Self { force_setup }
    }
}

impl From<DoctorArgs> for DoctorInput {
    fn from(args: DoctorArgs) -> Self {
        // `strict` only picks the exit code, which `app` decides from the
        // outcome; the action reads the same hall either way.
        let DoctorArgs {
            github,
            fix,
            strict: _,
            since,
            semantic,
        } = args;
        Self {
            github,
            fix,
            since,
            no_history: false,
            semantic,
        }
    }
}

/// Colour control for the root command. See [`Cli::color`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ColorMode {
    /// Follow `NO_COLOR` / `FORCE_COLOR` / tty detection.
    Auto,
    /// Force colour on.
    Always,
    /// Force colour off.
    Never,
}

impl ColorMode {
    /// The `Option<bool>` override `infra::term::colour` expects. `cli`
    /// cannot import `infra` itself (see the layering table) — this is a
    /// plain value conversion, applied by `bin/ivar.rs`, which can reach
    /// both `cli` and `infra`.
    #[must_use]
    pub const fn as_override(self) -> Option<bool> {
        match self {
            Self::Auto => None,
            Self::Always => Some(true),
            Self::Never => Some(false),
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/cli/root.rs"]
mod tests;
