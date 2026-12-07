use clap::{Args, Subcommand};

#[derive(Debug, Subcommand)]
pub enum ContextCommand {
    /// Show what context a session here will receive, what it costs and what ivar cannot see.
    ///
    /// A static inventory: nothing is started and nothing is written. Tokens
    /// are always a range with the method that made them; bytes are exact.
    /// `--json` prints the `ivar.context.inspect/1` schema with every source.
    Inspect(InspectArgs),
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
}

impl From<InspectArgs> for crate::action::context::inspect::InspectInput {
    fn from(args: InspectArgs) -> Self {
        let InspectArgs {
            detail,
            class,
            model,
        } = args;
        Self {
            detail,
            class,
            model,
            home: None,
            hall_only: false,
        }
    }
}
