//! `ivar feature push` and `ivar feature pull`: a feature's portable state on
//! `refs/ivar/features/<feature>` of the hall remote, its promoted repos'
//! branches on their own remotes.
//!
//! The hall's `main` never carries these files (ADR-0005); the snapshot ref
//! does. The hall remote is the remote of the hall branch's upstream, so a
//! feature travels wherever the hall itself does.

use crate::domain::name::FeatureName;
use crate::error::{Failure, FixAction, Warning};
use crate::git::{self, RepoState};
use crate::store::layout::Layout;

pub mod list;
pub mod pull;
pub mod push;

pub(crate) mod lifecycle;

/// The name of the hall remote: the remote of the hall branch's upstream.
///
/// # Errors
///
/// Returns [`Failure`] `feature.remote_absent` when the hall branch has no
/// upstream (or the hall is not a git repository), or when the hall's git
/// state cannot be read.
pub fn hall_remote(layout: &Layout, git: &impl git::Git) -> Result<String, Failure> {
    let RepoState {
        branch, upstream, ..
    } = git.repo_state(layout.root())?;
    upstream.map(|upstream| upstream.remote).ok_or_else(|| {
        Failure::blocked(
            "feature.remote_absent",
            "the hall branch has no upstream, so a feature has no remote to travel through",
        )
        .expected("a hall branch that tracks a branch on the hall remote")
        .actual(branch.map_or_else(
            || "the hall is not on a branch".to_owned(),
            |branch| format!("branch `{branch}` has no upstream"),
        ))
        .fix(FixAction::safe(
            "hall.set_upstream",
            "Push the hall once with `git push -u origin main`, then retry.",
        ))
    })
}

/// `refs/ivar/features/<feature>`: where the feature's snapshot lives on the
/// hall remote.
#[must_use]
pub fn snapshot_ref(feature: &FeatureName) -> String {
    format!("refs/ivar/features/{feature}")
}

/// `sync_feature`'s warnings in a caller's words: `feature.sync_refused`
/// becomes `refused`, any other code `failed`.
pub(crate) fn recode(
    warnings: Vec<Warning>,
    refused: &'static str,
    failed: &'static str,
) -> Vec<Warning> {
    warnings
        .into_iter()
        .map(|warning| {
            let code = if warning.code == "feature.sync_refused" {
                refused
            } else {
                failed
            };
            Warning::new(code, warning.subject, warning.what)
        })
        .collect()
}
