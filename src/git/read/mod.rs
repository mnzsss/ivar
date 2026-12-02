//! Reads, through `git2`. Never the network.
//!
//! ADR-0001 §3 splits git in two: this half answers questions, and it does so
//! in-process because spawning a subprocess to ask "is this a repository?"
//! costs more than the answer is worth, and because parsing porcelain output is
//! a second place for the answer to be wrong.
//!
//! `git2` is built with `default-features = false`, which leaves libgit2 with
//! no HTTPS and no SSH transport at all. That is not a limitation to work
//! around — it is the rule made structural. Anything here that tried to reach a
//! remote would fail to link, so the split cannot quietly erode.
//!
//! Split by what is asked: [`state`] about the repository and its `HEAD`,
//! [`history`] about commits and branches, [`worktree`] about the files.

mod history;
mod state;
mod worktree;

use camino::Utf8Path;

use super::Error;

pub(crate) use history::{
    divergence, is_ancestor, list_branches, list_origin_branches, merge_base, path_at_commit,
    revision_commit,
};
pub(crate) use state::{
    head_branch, is_rebase_in_progress, repo_state, target_state, worktree_git_dir,
};
pub(crate) use worktree::{diff_worktree_files, is_path_ignored, tracked_files};

// The unit tests reach these through `use super::*`.
#[cfg(test)]
use super::{Operation, TargetState};
#[cfg(test)]
use crate::infra::hash;
#[cfg(test)]
use state::operation_in_progress;

/// Resolve `rev` to a commit id in `repository`, or say why it could not be —
/// git's own sentence for a revision that does not exist.
fn resolve(
    repository: &git2::Repository,
    git_dir: &Utf8Path,
    rev: &str,
) -> Result<git2::Oid, Error> {
    repository
        .revparse_single(rev)
        .and_then(|object| object.peel_to_commit())
        .map(|commit| commit.id())
        .map_err(|source| Error::Refused {
            command: format!("git -C {git_dir} rev-parse {rev}"),
            detail: source.message().to_owned(),
        })
}

/// Open `path` as a repository, or say clearly that it is not one.
fn open(path: &Utf8Path) -> Result<git2::Repository, Error> {
    git2::Repository::open(path).map_err(|source| Error::NotARepository {
        path: path.to_path_buf(),
        detail: source.message().to_owned(),
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/git/read.rs"]
mod tests;
