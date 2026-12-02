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

/// Arguments for `ivar feature pull`.
#[derive(Debug, Args)]
pub struct FeaturePullArgs {
    /// The feature to pull. It need not exist on this machine yet.
    pub feature: String,
    /// Discard local changes to the feature that were never pushed.
    #[arg(long)]
    pub force: bool,
}

/// Arguments for `ivar feature list`.
#[derive(Debug, Args)]
pub struct FeatureListArgs {
    /// List the features whose snapshot is on the hall remote instead: each
    /// one's last push time, and whether this hall has it or is behind it.
    /// Reads the remote; pulls nothing.
    #[arg(long)]
    pub remote: bool,
}
