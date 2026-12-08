use clap::{Args, Subcommand};

#[derive(Debug, Subcommand)]
pub enum ContextCommand {
    /// Show what context a session here will receive, what it costs and what ivar cannot see.
    ///
    /// Static by default. Only `--save` writes a snapshot. Tokens
    /// are always a range with the method that made them; bytes are exact.
    /// `--json` prints the `ivar.context.inspect/1` schema with every source.
    Inspect(InspectArgs),
    /// Compare two context snapshots: sources added, removed and changed.
    ///
    /// Name a snapshot saved with `inspect --save`, or a session id for the
    /// snapshot taken when that session started. Bytes always compare; tokens
    /// counted with different methods or factors are `incomparable`.
    Diff(DiffArgs),
    /// Delete what the context module stores. With no flag, delete all of it.
    Forget(ForgetArgs),
    /// Report the tokens a session's requests used, as its harness logged them.
    ///
    /// Imports what is new in the Claude Code and Codex logs, then shows what
    /// was observed, cached, attributed to the inventory and what it cost.
    /// Prompts and outputs are never stored.
    Report(ReportArgs),
}

/// Options for `ivar context report`.
#[derive(Debug, Args)]
pub struct ReportArgs {
    /// An ivar or harness session id (default: the last one imported).
    #[arg(value_name = "session")]
    pub session: Option<String>,
}

impl From<ReportArgs> for crate::action::context::report::ReportInput {
    fn from(args: ReportArgs) -> Self {
        let ReportArgs { session } = args;
        Self { session }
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
    /// Delete only this snapshot.
    #[arg(long, value_name = "name")]
    pub snapshot: Option<String>,

    /// Delete only telemetry.
    #[arg(long)]
    pub telemetry: bool,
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
        } = args;
        Self {
            snapshot,
            telemetry,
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

    /// Connect to each hall MCP server to measure its tool catalog.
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
            live_mcp,
            full,
        } = args;
        Self {
            detail,
            class,
            model,
            save,
            live_mcp,
            full,
            home: None,
            hall_only: false,
        }
    }
}
