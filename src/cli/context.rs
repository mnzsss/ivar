use clap::{Args, Subcommand};

#[derive(Debug, Subcommand)]
pub enum ContextCommand {
    /// Show what context a session here will receive, what it costs and what ivar cannot see.
    ///
    /// Static by default. Only `--save` writes a snapshot. Tokens
    /// are always a range with the method that made them; bytes are exact.
    /// `--json` prints the `ivar.context.inspect/1` schema with every source.
    Inspect(InspectArgs),
    /// Suggest context sources for a feature task packet.
    ///
    /// A skill in the task's scope is `available`, costed by its catalog
    /// entry, until the packet's `**Context:** include` names it.
    Suggest { feature: String, task: String },
    /// Rank local skills for a query using catalog metadata and retained direct use.
    ///
    /// Searches the current Hall and repo inventory plus global user skills.
    /// Outside a Hall, searches global user skills. Categories and the optional
    /// phase affect ordering. The report keeps candidates with unknown exposure
    /// and shows unknown history when direct use could not be established.
    /// Returns up to eight suggestions and leaves native activation intact.
    /// `--json` prints the `ivar.context.skills/1` schema.
    Skills(SkillCategoryArgs),
    /// Show the context profile a session here would use, and where each
    /// setting comes from.
    ///
    /// Layers apply hall, then `.ivar/local.json`; `--profile` chooses which
    /// profile resolves. Names the profile cites that the hall does not have
    /// are errors, as they are for `session start`.
    Profile(ProfileArgs),
    /// Compare two context snapshots: sources added, removed and changed.
    ///
    /// Name a snapshot saved with `inspect --save`, or a session id for the
    /// snapshot taken when that session started. Bytes always compare; tokens
    /// counted with different methods or factors are `incomparable`.
    Diff(DiffArgs),
    /// Propose where context should live, show the exact edit, and apply only
    /// what you approve.
    ///
    /// Proposals come from findings, the inventory and usage, each with an
    /// origin, a destination and a reason. With no flag (or `--dry-run`) it
    /// shows the diffs and changes no hall file; it saves the proposals under
    /// `.ivar/context/proposals/`. `--apply` writes hall files only, after a
    /// backup; a repo file is never written, its proposal becomes a plan
    /// draft in `--feature`. A proposal whose sources changed is refused.
    Optimize(OptimizeArgs),
    /// Delete what the context module stores. With no flag, delete all of it.
    Forget(ForgetArgs),
    /// Tie a harness subagent to the task it was dispatched for.
    ///
    /// Appends an attempt to `<feature>/<task>`: the first is the task's own
    /// agent, every later one a retry. `ivar context report` then sums usage
    /// per task by these ids. You rarely call it: when a subagent prompt starts
    /// with `agent:<feature>/<task>`, the capture hook binds the `agentId` of
    /// the tool result by itself, once per id. Call it as the fallback, with the
    /// id the harness gave the subagent; when it gave none, do not call it.
    Bind(BindArgs),
    /// Show which skills, tools and MCP servers recorded sessions used.
    ///
    /// Reads the tool calls `memory.db` already holds, kept 30 days: per
    /// skill the invocations, sessions, last use, bytes loaded at start and
    /// their ratio (a skill never used sorts first); per tool and MCP server
    /// the calls, sessions and failures. Names and counts only, never a
    /// call's input. `--json` prints the `ivar.context.usage/1` schema.
    Usage(UsageArgs),
    #[command(hide = true)]
    Snapshot(SnapshotArgs),
    /// Say whether the context a task's agent received is still current.
    ///
    /// Hashes every source of the `agent:<feature>/<task>` snapshot again.
    /// `context: stale` names the sources that changed or vanished and the
    /// action to take; `unknown` means a source was never recorded.
    Check(CheckArgs),
    /// Report the tokens a session's requests used, as its harness logged them.
    ///
    /// Imports what is new in the Claude Code and Codex logs, then shows what
    /// was observed, cached, attributed to the inventory and what it cost.
    /// Prompts and outputs are never stored.
    ///
    /// When the session has request captures, a captured section compares the
    /// input tokens the provider reported with ivar's approximate estimate for
    /// the same request body, lists captured tools the session's profile
    /// denies, and says whether tool schemas were deferred.
    ///
    /// Each session also carries `outcomes` (`delivery.*`, `guard.denied` and
    /// prompt counts) and, when a capture or the transcript measured it,
    /// `first_request` (the first request by class). `--list` sums the cost of
    /// the sessions that have one and reports `cost_unpriced_sessions`.
    Report(ReportArgs),
    /// Turn request captures into samples for the token calibration guide.
    ///
    /// Prints, per model family, the sample count, the 5th and 95th percentile
    /// of `reported_tokens / o200k_tokens` and the share of samples inside the
    /// current and the candidate range. Numbers only; it writes nothing and
    /// never edits the factor table.
    Calibrate(CalibrateArgs),
    /// Capture the model requests of every Claude Code session in the hall.
    ///
    /// `on` starts a detached loopback proxy and points the hall's
    /// `.claude/settings.local.json` `env.ANTHROPIC_BASE_URL` at it. It needs
    /// `{"context":{"capture":{"enabled":true}}}` in `.ivar/local.json`.
    /// `off` stops it and removes only the value ivar wrote. While the proxy is
    /// down every Claude Code request in the hall fails: run `off`.
    Capture(CaptureArgs),
}

/// Options for `ivar context capture`.
#[derive(Debug, Args)]
pub struct CaptureArgs {
    #[command(subcommand)]
    pub command: CaptureCommand,
}

#[derive(Debug, Subcommand)]
pub enum CaptureCommand {
    /// Start the hall capture proxy and point the hall's Claude Code at it.
    On,
    /// Stop the proxy and remove the base URL ivar wrote.
    Off,
    /// Say whether the proxy is `running`, `down` or `off`.
    Status,
    #[command(hide = true)]
    Serve {
        #[arg(long)]
        proxy_id: String,
    },
}

/// Options for `ivar context calibrate`.
#[derive(Debug, Args)]
pub struct CalibrateArgs {
    /// Use the request captures of every retained session as the samples.
    #[arg(long, required = true)]
    pub captures: bool,
}

/// Options for `ivar context optimize`.
#[derive(Debug, Args)]
pub struct OptimizeArgs {
    /// Show the proposals and their diffs and change nothing (the default).
    #[arg(long, conflicts_with = "apply")]
    pub dry_run: bool,

    /// Apply these proposals, by id.
    #[arg(long, value_name = "id", num_args = 1..)]
    pub apply: Vec<String>,

    /// Apply without asking. Required when no terminal can be asked.
    #[arg(long, requires = "apply")]
    pub yes: bool,

    /// The existing feature a repo-file proposal becomes a plan draft in.
    #[arg(long, value_name = "name", requires = "apply")]
    pub feature: Option<String>,
}

impl From<OptimizeArgs> for crate::action::context::optimize::OptimizeInput {
    fn from(args: OptimizeArgs) -> Self {
        let OptimizeArgs {
            dry_run: _,
            apply,
            yes,
            feature,
        } = args;
        Self {
            apply,
            yes,
            feature,
        }
    }
}

#[derive(Debug, Args)]
pub struct SnapshotArgs {
    #[arg(long)]
    pub native: String,
}

/// Options for `ivar context bind`.
#[derive(Debug, Args)]
pub struct BindArgs {
    /// The task, as `<feature>/<task>`.
    #[arg(value_name = "task")]
    pub task: String,

    /// The id the harness gave the subagent.
    #[arg(value_name = "agent_id")]
    pub agent_id: String,
}

impl From<BindArgs> for crate::action::context::bind::BindInput {
    fn from(args: BindArgs) -> Self {
        let BindArgs { task, agent_id } = args;
        Self { task, agent_id }
    }
}

/// Options for `ivar context check`.
#[derive(Debug, Args)]
pub struct CheckArgs {
    /// The task, as `<feature>/<task>`.
    #[arg(value_name = "task")]
    pub task: String,
}

impl From<CheckArgs> for crate::action::context::check::CheckInput {
    fn from(args: CheckArgs) -> Self {
        let CheckArgs { task } = args;
        Self { task }
    }
}

/// Options for `ivar context profile`.
#[derive(Debug, Args)]
pub struct ProfileArgs {
    /// Resolve this profile instead of the default.
    #[arg(long, value_name = "name")]
    pub profile: Option<String>,
}

impl From<ProfileArgs> for crate::action::context::profile::ProfileInput {
    fn from(args: ProfileArgs) -> Self {
        let ProfileArgs { profile } = args;
        Self { profile }
    }
}

/// Options for `ivar context report`.
#[derive(Debug, Args)]
pub struct ReportArgs {
    /// An ivar or harness session id (default: the last one imported).
    #[arg(value_name = "session")]
    pub session: Option<String>,

    /// List every imported session on one line each, with a total.
    #[arg(long, conflicts_with = "session")]
    pub list: bool,

    /// Report the tokens and cost of every session a feature used.
    #[arg(long, value_name = "feature", conflicts_with_all = ["session", "list"])]
    pub feature: Option<String>,
}

impl From<ReportArgs> for crate::action::context::report::ReportInput {
    fn from(args: ReportArgs) -> Self {
        let ReportArgs {
            session,
            list,
            feature: _,
        } = args;
        Self { session, list }
    }
}

/// Options for `ivar context diff`.
#[derive(Debug, Args)]
pub struct DiffArgs {
    /// The older snapshot.
    #[arg(value_name = "a")]
    pub before: String,

    /// The newer snapshot.
    #[arg(value_name = "b")]
    pub after: String,
}

/// Options for `ivar context forget`.
#[derive(Debug, Args)]
pub struct ForgetArgs {
    /// Delete this snapshot.
    #[arg(long, value_name = "name")]
    pub snapshot: Option<String>,

    /// Delete imported telemetry.
    #[arg(long)]
    pub telemetry: bool,

    /// Delete all request captures.
    #[arg(long)]
    pub captures: bool,
}

impl From<DiffArgs> for crate::action::context::diff::DiffInput {
    fn from(args: DiffArgs) -> Self {
        let DiffArgs { before, after } = args;
        Self { before, after }
    }
}

impl From<ForgetArgs> for crate::action::context::forget::ForgetInput {
    fn from(args: ForgetArgs) -> Self {
        let ForgetArgs {
            snapshot,
            telemetry,
            captures,
        } = args;
        Self {
            snapshot,
            telemetry,
            captures,
        }
    }
}

/// Options for `ivar context inspect`.
#[derive(Debug, Args)]
pub struct InspectArgs {
    /// List every source, not only the class totals.
    #[arg(long)]
    pub detail: bool,

    /// Show one class and its sources: policy, instruction, skill, tool_schema,
    /// memory, injected or external.
    #[arg(long, value_name = "class")]
    pub class: Option<String>,

    /// Count tokens for this model (default: claude).
    #[arg(long, value_name = "model")]
    pub model: Option<String>,

    /// Keep this inventory as a snapshot until you delete it.
    #[arg(long, value_name = "name")]
    pub save: Option<String>,

    /// With `--save agent:<feature>/<task>`, also record this task context id
    /// (`instruction:`, `memory:` or `graph:`). Repeat for each include.
    #[arg(long, value_name = "id", requires = "save")]
    pub include: Vec<String>,

    /// Connect to each hall MCP server to measure its tool catalog. A server
    /// that needs a login is measured with the hall token `ivar mcp auth`
    /// stored; without one it stays unknown and is not contacted.
    #[arg(long)]
    pub live_mcp: bool,

    /// Add absolute paths and full hashes to the export. Check it before sharing.
    #[arg(long)]
    pub full: bool,
}

impl From<InspectArgs> for crate::action::context::inspect::InspectInput {
    fn from(args: InspectArgs) -> Self {
        let InspectArgs {
            detail,
            class,
            model,
            save,
            include,
            live_mcp,
            full,
        } = args;
        Self {
            detail,
            class,
            model,
            save,
            include,
            live_mcp,
            full,
            home: None,
            hall_only: false,
        }
    }
}

/// Options for `ivar context usage`.
#[derive(Debug, Args)]
pub struct UsageArgs {
    /// Only calls from the last N days, as `7d` (limited to the 30-day retention).
    #[arg(long, value_name = "Nd", value_parser = parse_days)]
    pub since: Option<u64>,
    /// Include a conservative summary of historical skill-selection evidence.
    #[arg(long)]
    pub detail: bool,
}

fn parse_days(value: &str) -> Result<u64, String> {
    value
        .strip_suffix('d')
        .unwrap_or(value)
        .parse::<u64>()
        .ok()
        .filter(|days| *days > 0)
        .ok_or_else(|| format!("`{value}` is not a number of days like `7d`"))
}

impl From<UsageArgs> for crate::action::context::usage_view::UsageInput {
    fn from(args: UsageArgs) -> Self {
        Self {
            since_days: args.since,
            detail: args.detail,
        }
    }
}

/// Options for `ivar context skills`.
#[derive(Debug, Args)]
pub struct SkillCategoryArgs {
    /// Search terms for ranking.
    #[arg(long, value_parser = parse_query)]
    pub query: String,

    /// Registered repo to use for ranking.
    #[arg(long)]
    pub repo: Option<String>,

    /// Explicit phase to align with skill metadata.
    #[arg(long, value_enum)]
    pub phase: Option<crate::action::context::skill_categories::SkillPhase>,

    /// Compare ranked results with a metadata-only control on the same eligible pool.
    #[arg(long)]
    pub compare_flat: bool,
}

fn parse_query(query: &str) -> Result<String, String> {
    if query.trim().is_empty() {
        return Err("the skill query must be non-empty".into());
    }
    Ok(query.to_owned())
}

impl From<SkillCategoryArgs> for crate::action::context::skill_categories::SkillCategoryInput {
    fn from(args: SkillCategoryArgs) -> Self {
        Self {
            query: args.query,
            repo: args.repo,
            phase: args.phase,
        }
    }
}
