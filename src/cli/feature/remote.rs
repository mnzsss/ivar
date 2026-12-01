//! Arguments for the verbs that move a feature between machines.

use clap::Args;

/// Arguments for `ivar feature push`.
#[derive(Debug, Args)]
pub struct FeaturePushArgs {
    /// The feature to push.
    pub feature: Option<String>,
    /// Replace a remote tip another machine pushed. Leased on the remote
    /// tip read in this run (the tip this machine last saw), so nothing
    /// newer than what this run read is ever overwritten.
    #[arg(long)]
    pub force: bool,
}
