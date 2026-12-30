//! `ivar feature rename <feature> [--name <name>] [--branch <branch>]` —
//! rename a feature, its branch, or both.
//!
//! Rename is the identity transition: it can change `Feature.name`,
//! `Feature.branch`, or both, and every consequence of that change — each
//! promoted repo's local branch and worktree path, its remote branch when
//! published, direct children's `parent`, live sessions, and `plans/<name>/`
//! — moves together, or none of it does.
//!
//! # Preflight, then mutate — never the other way around
//!
//! Every local and remote precondition (source/target collisions, dependent
//! feature/session readability, per-repo worktree/branch state, delivery
//! remote reachability, open PRs) is checked and aggregated into one
//! [`Failure::blocked`] before anything is written. See [`preflight`].
//!
//! # A durable, resumable, reversible transition
//!
//! Once preflight passes, a [`Transition`] marker is written under the
//! *source* feature's directory (`.ivar/features/<old-name>/.renaming`) —
//! chosen over the destination, unlike [`super::super::session::conversion`]'s
//! marker, because the destination directory does not exist yet at this
//! point and the source directory is guaranteed to exist until the very last
//! forward step. The marker moves with the feature directory when the name
//! changes, so a resumed rename looks for it at both the source and
//! destination `.ivar/features/` paths.
//!
//! Every step is idempotent, both forward and in reverse: each checks
//! whatever postcondition it is trying to reach and only does the missing
//! work, so a crash at any point — mid-step, mid-rollback — is safe to retry
//! by running `ivar feature rename` again with the same arguments. A
//! mutation failure walks the completed steps backward, undoing each with
//! the same disk-state-derived idempotency, and only removes the marker once
//! the source state (on rollback) or the target state (on success) is fully
//! restored. If an inverse cannot complete safely — most commonly, a remote
//! ref changed out from under it — the marker is kept and the failure names
//! the exact divergence and the manual recovery required.

use std::io;

use camino::Utf8PathBuf;
use serde::Serialize;

use crate::action::Ctx;
use crate::domain::name::{BranchName, FeatureName, RepoName};
use crate::error::{Failure, FixAction, Outcome, WriteHuman};
use crate::git;
use crate::infra::fs;
use crate::store::layout::Layout;

use super::super::{discover_hall, read_manifest};
use super::relations;

mod plan;
mod snapshot;
mod steps;

/// What `ivar feature rename` needs.
#[derive(Debug, Clone)]
pub struct RenameInput {
    /// The feature to rename.
    pub feature: String,
    /// The new name, unvalidated. `None` leaves the name unchanged.
    pub name: Option<String>,
    /// The new branch, unvalidated. `None` leaves the branch unchanged.
    pub branch: Option<String>,
}

/// One promoted repo's rename outcome.
#[derive(Debug, Clone, Serialize)]
pub struct RepoRenameOutcome {
    /// The repo that was renamed.
    pub repo: RepoName,
    /// Whether its local branch was renamed. `false` when only the feature
    /// name changed.
    pub branch_renamed: bool,
    /// Whether its worktree moved to a new path. `false` when only the
    /// feature name changed.
    pub worktree_moved: bool,
    /// The remote outcome, when the repo has a configured delivery remote and
    /// the old branch was published there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
}

/// What `ivar feature rename` did.
#[derive(Debug, Clone, Serialize)]
pub struct RenameOutcome {
    /// The hall root this ran against.
    pub root: Utf8PathBuf,
    /// The feature's identity before the rename.
    pub old_name: FeatureName,
    /// The feature's identity after the rename.
    pub new_name: FeatureName,
    /// The branch before the rename.
    pub old_branch: BranchName,
    /// The branch after the rename.
    pub new_branch: BranchName,
    /// One entry per promoted repo, in name order.
    pub repos: Vec<RepoRenameOutcome>,
}

impl WriteHuman for RenameOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        if self.old_name == self.new_name {
            writeln!(
                w,
                "Renamed feature `{}`'s branch from `{}` to `{}` in {}",
                self.old_name, self.old_branch, self.new_branch, self.root
            )?;
        } else if self.old_branch == self.new_branch {
            writeln!(
                w,
                "Renamed feature `{}` to `{}` in {}",
                self.old_name, self.new_name, self.root
            )?;
        } else {
            writeln!(
                w,
                "Renamed feature `{}` to `{}` (branch `{}` to `{}`) in {}",
                self.old_name, self.new_name, self.old_branch, self.new_branch, self.root
            )?;
        }
        for repo in &self.repos {
            let mut moved = Vec::new();
            if repo.branch_renamed {
                moved.push("branch");
            }
            if repo.worktree_moved {
                moved.push("worktree");
            }
            if !moved.is_empty() {
                writeln!(w, "  {}: {} renamed", repo.repo, moved.join(" and "))?;
            }
            if let Some(remote) = &repo.remote {
                writeln!(w, "  {}: {remote}", repo.repo)?;
            }
        }
        Ok(())
    }
}

fn rename_blocked(blockers: &[plan::Blocker]) -> Failure {
    Failure::blocked(
        "rename.blocked",
        "Rename blocked by preflight checks".to_owned(),
    )
    .details(serde_json::to_value(blockers).unwrap_or(serde_json::Value::Null))
}

/// Rename `input.feature`'s name, branch, or both.
///
/// Refuses — before any mutation — when neither target value actually
/// differs from the current one, when the source feature or any dependent
/// (child, session) cannot be read, when a target name/branch/path collides
/// with something else, or when a promoted repo's remote state cannot be
/// established or has an open PR against the old branch. See [`preflight`]
/// for the whole gate.
///
/// If an interrupted rename's marker is found for `input.feature` (at either
/// its old or new identity), it is resumed regardless of what `input` asks
/// for — the marker wins, exactly as `session convert`'s does. Going forward
/// still needs the writer reservations to be clear, as for a fresh rename.
pub fn rename(ctx: &Ctx, input: RenameInput) -> Outcome<RenameOutcome> {
    let layout = discover_hall(ctx)?;
    let _repo_store = crate::action::repo::lock_store(&layout)?;
    let manifest = read_manifest(&layout)?;
    let git = git::System;

    let feature_name = FeatureName::new(input.feature)?;

    // Writer reservations are keyed by the feature's name. Holding the routing
    // state from the check below to the end of the rename keeps a concurrent
    // `workflow select` from reserving under the old name in between; it waits,
    // and then finds no live run under that name. The order is always run lock
    // (taken by `select` only), then this lock, and nothing here takes a run
    // lock, so the two cannot wait on each other.
    let routing = crate::store::workflow_state::hold(&layout)?;

    // An interrupted rename for this feature wins over the request — the
    // marker may live at the old or the new identity depending on how far a
    // previous attempt got, so both are checked before ordinary validation
    // runs (which would otherwise misjudge a feature already mid-move).
    if let Some((anchor, transition)) = steps::find_transition(&layout, &feature_name)? {
        // The crash that left the marker also left the state unheld: a writer
        // may have reserved a packet under the old name since. Going on would
        // orphan it, so the reservations are checked again, as they are for a
        // fresh rename. Rolling back restores the old name and needs no check.
        if transition.direction == steps::Direction::Forward
            && let Some(blocker) = plan::open_writers_blocker(
                &routing,
                &transition.plan.old_feature.name,
                &transition.plan.new_name,
            )
        {
            return Err(rename_blocked(&[blocker]));
        }
        let moved = transition.plan.snapshot.is_some();
        return steps::resume(&layout, &manifest, &git, &anchor, transition)
            .map(|report| snapshot::publish_renamed(&layout, report, moved));
    }

    let renamed_name = input
        .name
        .map(FeatureName::new)
        .transpose()?
        .unwrap_or_else(|| feature_name.clone());
    let renamed_branch_input = input.branch.map(BranchName::new).transpose()?;

    let source = relations::read_feature(&layout, &feature_name)?;
    let renamed_branch = renamed_branch_input
        .clone()
        .unwrap_or_else(|| source.branch.clone());

    if renamed_name == source.name && renamed_branch == source.branch {
        return Err(Failure::blocked(
            "feature.rename_noop",
            format!("`{feature_name}` already has that name and branch"),
        )
        .expected("a new name and/or a new branch")
        .actual("both supplied values equal the feature's current ones")
        .fix(FixAction::safe(
            "feature.rename_change_something",
            "Pass `--name` and/or `--branch` with a value that actually differs.",
        )));
    }

    let plan = plan::build(
        &layout,
        &routing,
        &manifest,
        &git,
        &source,
        renamed_name,
        renamed_branch_input.as_ref(),
    )?;

    if !plan.1.is_empty() {
        return Err(rename_blocked(&plan.1));
    }

    let moved = plan.0.snapshot.is_some();
    steps::run(&layout, &manifest, &git, &plan.0)
        .map(|report| snapshot::publish_renamed(&layout, report, moved))
}

/// Whether a rename that involves `feature` was started and has neither
/// finished nor rolled back: a `.renaming` marker sits in the feature's own
/// directory, or any marker names it as the old or the new identity.
///
/// A crash between moving the directory and finishing leaves both names
/// resolving to one directory, so anything keyed by the name (a writer
/// reservation, a persisted override) must wait until the rename is finished by
/// running it again, or rolled back. Callers hold the routing-state lock, as the
/// rename does, so the answer cannot change under them.
///
/// # Errors
///
/// [`Failure`] when the features directory cannot be read.
pub(crate) fn is_pending(layout: &Layout, feature: &FeatureName) -> Result<bool, Failure> {
    if fs::is_file(&layout.feature_dir(feature).join(".renaming"))? {
        return Ok(true);
    }
    Ok(steps::find_transition(layout, feature)?.is_some())
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/feature/rename.rs"]
mod tests;
