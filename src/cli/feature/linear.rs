//! `--skip-linear-check`, the flag of every command that compares a feature
//! planned in Linear with its issue.

use clap::Args;

/// The shared flag.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args)]
pub struct LinearCheckArgs {
    /// Go on when Linear cannot be read, recording REASON. A human decision:
    /// never pass it on your own. A text that changed still refuses.
    #[arg(long, value_name = "REASON")]
    pub skip_linear_check: Option<String>,
}
