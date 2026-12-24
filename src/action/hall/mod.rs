//! `hall`: the verbs that act on the hall itself — `init · status · doctor ·
//! cleanup · migrate · sync`.
//!
//! Each verb lives in its own file (`init.rs`, `status.rs`, `doctor.rs`,
//! `migrate.rs`, `cleanup.rs`, `sync.rs`); this facade owns what they share — the
//! discovery/read helpers — and reexports the public command surface so
//! `action::hall::{init, status, …}` keeps its established names. The
//! interactive prompt these verbs used to share now lives in the
//! [`Confirm`](crate::action::confirm) seam on [`Ctx`], decided once by
//! `bin/ivar.rs`.

use crate::error::Failure;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

use super::Ctx;

mod cleanup;
mod doctor;
mod init;
mod init_git;
mod migrate;
mod policy_hint;
mod resolve;
mod resolver;
mod status;
mod sync;

pub use crate::domain::finding::Finding;
pub use cleanup::CleanupOutcome;
pub use cleanup::cleanup;
pub(crate) use doctor::feature_worktrees;
pub use doctor::{
    BranchPullRequest, DoctorInput, DoctorOutcome, GhLookup, PullRequestLookup, PullRequestState,
    SemanticStatus, diagnose_mcp_auth, doctor, doctor_with,
};
pub use init::InitInput;
pub use init::InitOutcome;
pub use init::init;
pub use migrate::{MigrateOutcome, RollbackOutcome, migrate, rollback};
pub use status::RepoStatusEntry;
pub use status::StatusOutcome;
pub use status::status;
pub use sync::{
    GENERAL_MESSAGE, HallSync, OperationCommit, SyncHealth, SyncRequest, Trigger, sync, sync_hall,
    sync_health, sync_state, system_sync_health,
};

/// The hall [`Ctx::cwd`] is inside, or a [`Failure`] saying there is none.
/// Shared with the other verbs that operate on the current hall.
fn discover_hall(ctx: &Ctx) -> Result<Layout, Failure> {
    super::discover_hall(ctx)
}

/// The manifest [`Layout::discover`] just proved exists.
fn read_manifest(layout: &Layout) -> Result<Manifest, Failure> {
    super::read_manifest(layout)
}

#[cfg(test)]
#[path = "../../../tests/unit/action/hall.rs"]
mod tests;
