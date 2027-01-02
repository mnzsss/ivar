//! The only module that knows git exists.
//!
//! # One trait, two backends
//!
//! Reads go through `git2` ([`read`]); mutations and anything touching a remote
//! shell out to the `git` binary ([`exec`]). Callers see [`Git`] and cannot tell
//! which half answered. ADR-0001 §3 has the full reasoning; the short version is
//! that the worst bug in the closest prior art was libgit2's SSH transport
//! against a key held in hardware, and that `git worktree add` through the CLI
//! produces a stock layout — which is the cheapest way to pass the third-party
//! git-TUI gate (`lazygit` broke on output that was perfectly legal).
//!
//! The split also makes `depends=('git')` in the PKGBUILD coherent rather than
//! contradictory: the binary genuinely is required.
//!
//! # Why this is a trait when nothing mocks it
//!
//! Tests never fake git. `tempfile::TempDir` plus a real `git init` is fast,
//! hermetic, and exercises the thing that actually ships — that rule is in
//! ARCHITECTURE.md and this module keeps it.
//!
//! The trait is not there for substitution. It is there so `action` is generic
//! over [`Git`] and therefore *cannot* reach around it into [`exec`] or
//! [`read`] for the one call where shelling out looked easier. Which backend
//! serves an operation is this module's decision to change, and a caller that
//! named `exec::clone_bare` directly would freeze it.
//!
//! # Layering
//!
//! `git` may import `infra` and `error`. Not `domain` — so branch and repo
//! names arrive here as `&str`, already validated by the newtypes in
//! [`crate::domain::name`] before they get this far. This module re-validates
//! nothing and assumes nothing; it passes what it is given to git and reports
//! what git says.
//!
// `pub(crate)`, so the boundary above is a fact and not a promise: nothing
// outside this module — in this crate or out of it — can name
// `git::exec::clone_bare` and freeze which backend serves an operation.
pub mod credential;
pub(crate) mod error;
pub(crate) mod exec;
pub mod linked;
pub(crate) mod protect;
pub(crate) mod read;

#[macro_use]
mod ops;
mod types;

pub use self::error::Error;
pub use self::protect::Protection;
pub use self::types::{
    BlobEvidence, CommitInfo, CommitOutcome, Conflict, Divergence, IncomingFile, IncomingFilter,
    Operation, PushOutcome, RepoState, Side, SkipReason, TargetState, Upstream, WorktreeDiff,
    WorktreeEntry,
};
pub(crate) use exec::folded;

use camino::{Utf8Path, Utf8PathBuf};

/// Everything `ivar` asks git to do.
///
/// See the module doc comment for why this is a trait. [`System`] is the one
/// production implementation; it routes each operation to whichever backend
/// ADR-0001 §3 assigns it.
///
/// The methods are written in `ops/`, one file per concern (`status`,
/// `history`, `write`, `remote`), and spliced in here by macro so the trait
/// stays one trait.
pub trait Git {
    git_status_methods!();
    git_history_methods!();
    git_write_methods!();
    git_remote_methods!();
}

fn resolve_worktree(
    git: &impl Git,
    git_dir: &Utf8Path,
    branch: &str,
) -> Result<Option<WorktreeEntry>, Error> {
    Ok(git
        .list_worktrees(git_dir)?
        .into_iter()
        .find(|entry| entry.branch.as_deref() == Some(branch)))
}

/// The worktree git reports for `branch`, wherever it lives — including a
/// prunable registration whose directory is gone. `None` when the bare clone
/// is absent or no worktree is on `branch`.
///
/// # Errors
///
/// Returns [`Error`] if the clone's existence cannot be checked or git
/// cannot list its worktrees.
pub fn lookup_worktree(
    git: &impl Git,
    bare: &Utf8Path,
    branch: &str,
) -> Result<Option<WorktreeEntry>, Error> {
    if crate::infra::fs::is_dir(bare)? {
        resolve_worktree(git, bare, branch)
    } else {
        Ok(None)
    }
}

/// Remove `entry` from the bare repository at `bare`: a live worktree is
/// removed, a prunable registration is pruned.
///
/// # Errors
///
/// Returns [`Error`] if git cannot remove or prune it.
pub fn remove_worktree_entry(
    git: &impl Git,
    bare: &Utf8Path,
    entry: &WorktreeEntry,
) -> Result<(), Error> {
    if entry.prunable {
        git.prune_worktrees(bare)
    } else {
        git.remove_worktree(bare, &entry.path)
    }
}

/// Whether `path` is inside a git work tree, its own or an enclosing one.
///
/// Asks `git rev-parse` rather than looking for `.git`, so a hall nested in a
/// containing repository counts and a `.git` file (a linked worktree) is not
/// missed. A missing `git` binary or an unreadable path answers `false`.
#[must_use]
pub fn inside_work_tree(path: &Utf8Path) -> bool {
    let command = exec::git()
        .args(["rev-parse", "--is-inside-work-tree"])
        .cwd(path);
    crate::infra::proc::capture(&command)
        .is_ok_and(|out| out.success() && out.stdout.trim() == "true")
}

/// The production [`Git`]: `git2` for reads, the `git` binary for mutations.
///
/// A unit struct with no configuration. Everything that varies — which
/// repository, which branch — is an argument, so one value serves the whole
/// process.
#[derive(Debug, Clone, Copy, Default)]
pub struct System;

impl Git for System {
    system_status_methods!();
    system_history_methods!();
    system_write_methods!();
    system_remote_methods!();
}

#[cfg(test)]
#[path = "../../tests/unit/git/mod.rs"]
mod tests;
