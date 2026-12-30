//! `--skip-linear-check`, the flag of every command that compares a feature
//! planned in Linear with its issue.

use clap::Args;

use super::{ExecuteCommand, FeatureCommand};

/// The shared flag.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args)]
pub struct LinearCheckArgs {
    /// Go on when Linear cannot be read, recording REASON. A human decision:
    /// never pass it on your own. A text that changed still refuses.
    #[arg(long, value_name = "REASON")]
    pub skip_linear_check: Option<String>,
}

impl FeatureCommand {
    /// The reason given with `--skip-linear-check`, on the commands that take it.
    #[must_use]
    pub fn skip_linear_check(&self) -> Option<String> {
        let args = match self {
            Self::Integrate(args) => &args.linear,
            Self::Deliver(args) => &args.linear,
            Self::Execute(ExecuteCommand::Start(args)) => &args.linear,
            Self::Execute(ExecuteCommand::Checkpoint(args)) => &args.linear,
            _ => return None,
        };
        args.skip_linear_check.clone()
    }
}
