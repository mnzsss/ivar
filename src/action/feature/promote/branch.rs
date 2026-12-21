//! Where a promoted branch starts, and when one that already exists is adopted.
//!
//! # The branch-from-base rule
//!
//! A feature's branch that does not yet exist is always created from the
//! **base** — the feature's declared `base` (or a `--base` override for this
//! one repo), and, absent either, the repo's `default_branch` from
//! `ivar.json`. Not from whatever the default worktree happens to be on:
//! `ivar.json` (or the feature's own declaration) is the one team-shared
//! statement of where a repo's work begins, so promotion never depends on the
//! local state of a worktree that a teammate may not have.
//!
//! The base is recorded on the promotion (`Promotion::base`) as a plain fact
//! about where the branch started, never re-derived by probing ancestry —
//! base is a statement about the future, not a measurement of the past. When
//! the declared base names a branch this repo does not have, promotion still
//! proceeds: it falls back to `default_branch`, records that as the fact, and
//! warns (`feature.base_absent`) naming the repo, the base that was asked
//! for, and the one that was used instead. A child with no `--base` whose
//! parent does not promote the repo first asks to promote the parent
//! (non-interactive runs refuse with `feature.parent_promotion_required`), so
//! the fallback applies only to an explicit base.
//!
//! # Adopting a branch that already exists
//!
//! The rule above says where a branch *starts*. It has nothing to say about a
//! branch that is already there, and promotion used to fail on one: it always
//! ran `git worktree add -b`, which refuses a name git already knows.
//!
//! That made three ordinary situations impossible. A teammate pushes a feature
//! branch and you promote the same feature. You delete a feature and recreate
//! it. You arrive at `ivar` with branches from whatever you used before. In
//! each, the branch is the work, and refusing to check it out is refusing the
//! work.
//!
//! So promotion looks first: a branch git already has is **adopted**, checked
//! out as-is with no rebase and no reset, and a branch it does not have is
//! created off `default_branch` as before. Adoption never moves a ref — the
//! commits on that branch are someone's work, and `promote` is not the verb
//! that rewrites it. `ivar feature rebase` is.
//!
//! A branch that exists only as `refs/remotes/origin/<branch>` is adopted too,
//! after a fetch: the local branch is created where the tracking ref points,
//! with its upstream set. When the fetch fails, the tracking ref from the last
//! successful fetch is adopted as it stands, with a warning.

use crate::action::repo::pull;
use crate::domain::feature::Feature;
use crate::domain::name::{BranchName, RepoName};
use crate::error::{Failure, FixAction, Warning};
use crate::git::{self, Git, TargetState};
use crate::store::layout::Layout;

use serde::Serialize;

/// Where the feature's branch comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchOrigin {
    /// A local branch already exists; adopted as-is.
    Local,
    /// Only `refs/remotes/origin/<branch>` exists; adopted as a local branch
    /// tracking it.
    Remote,
    /// Neither exists; cut from the base.
    Created,
}

/// Promotion works on the bare clone `ivar sync` materialised; it never
/// clones on its own (that would be network access inside a local verb). A
/// missing clone is therefore a "sync first" refusal, not a raw git error
/// from the worktree-add below.
pub(super) fn ensure_repo_cloned(
    git: &impl Git,
    bare: &camino::Utf8Path,
    repo_name: &RepoName,
) -> Result<(), Failure> {
    match git.target_state(bare)? {
        TargetState::Repository => Ok(()),
        TargetState::Occupied => Err(Failure::blocked(
            "repo.bare_not_cloned",
            format!("`{bare}` exists but is not a git repository"),
        )
        .expected("a bare clone, produced by `ivar sync`")
        .actual("a directory git does not recognise")
        .fix(FixAction::safe(
            "repo.sync_first",
            "Run `ivar sync` to rebuild what is missing under `.ivar/`.",
        ))),
        TargetState::Absent => Err(Failure::blocked(
            "repo.bare_not_cloned",
            format!("`{repo_name}` has no bare clone yet"),
        )
        .expected("the repo to have been cloned by `ivar sync`")
        .actual(format!("`{bare}` does not exist"))
        .fix(FixAction::safe(
            "repo.sync_first",
            "Run `ivar sync` to clone the repo, then promote again.",
        ))),
    }
}

/// The base is recorded as a fact about where the branch starts, never
/// re-derived by probing ancestry. When it was declared explicitly but names
/// a branch this repo does not have, promotion still proceeds — falling back
/// to `default_branch` and warning, rather than refusing — because the
/// declaration is usually right about *some* repo in the hall and simply does
/// not apply to this one.
pub(super) fn resolve_base_and_warn(
    existing_branches: &[String],
    declared_base: Option<&BranchName>,
    candidate_base: BranchName,
    default_branch: &BranchName,
    repo_name: &RepoName,
) -> (BranchName, Option<Warning>) {
    if declared_base.is_some()
        && !existing_branches
            .iter()
            .any(|existing| existing == candidate_base.as_str())
    {
        let warning = Warning::new(
            "feature.base_absent",
            repo_name.as_str(),
            format!(
                "declared base `{candidate_base}` does not exist in `{repo_name}`; used `{default_branch}` instead"
            ),
        );
        (default_branch.clone(), Some(warning))
    } else {
        (candidate_base, None)
    }
}

/// Check out `feature.branch` in `worktree` — adopted as-is when it already
/// exists (locally or as an `origin` tracking ref), or created off `base`
/// otherwise.
pub(crate) fn setup_or_adopt_branch(
    git: &impl git::Git,
    bare: &camino::Utf8Path,
    worktree: &camino::Utf8Path,
    feature: &Feature,
    origin: BranchOrigin,
    base: &BranchName,
) -> Result<(), Failure> {
    match origin {
        // Checked out as-is. No rebase, no reset: those commits are someone's
        // work, and `ivar feature rebase` is the verb that moves them.
        BranchOrigin::Local => git.add_worktree(bare, worktree, feature.branch.as_str())?,
        BranchOrigin::Remote => {
            git.add_worktree_tracking_origin(bare, feature.branch.as_str(), worktree)?;
        }
        BranchOrigin::Created => {
            git.create_branch_and_worktree(bare, feature.branch.as_str(), base.as_str(), worktree)?;
        }
    }
    Ok(())
}

/// Decide where `branch` comes from without touching the network: a local
/// branch, an `origin` tracking ref, or nowhere (to be created).
pub(super) fn branch_origin(
    git: &impl git::Git,
    bare: &camino::Utf8Path,
    local_branches: &[String],
    branch: &str,
) -> Result<BranchOrigin, git::Error> {
    if local_branches.iter().any(|existing| existing == branch) {
        return Ok(BranchOrigin::Local);
    }
    if git
        .list_origin_branches(bare)?
        .iter()
        .any(|remote| remote == branch)
    {
        return Ok(BranchOrigin::Remote);
    }
    Ok(BranchOrigin::Created)
}

/// The tip of `origin/<branch>` when the remote has `branch` and this bare
/// does not, read after fetching the bare; `None` when the bare already has
/// the branch or neither side does.
///
/// The fetch is the point. Nothing else in `promote` reaches the network,
/// and a branch another machine pushed reaches the bare only through one:
/// without it, promotion would create the branch off the base next to the
/// work it was meant to continue.
///
/// # Errors
///
/// Returns [`Failure`] when the fetch or a read of the bare fails.
pub(crate) fn remote_branch_to_adopt(
    git: &impl git::Git,
    layout: &Layout,
    repo: &RepoName,
    branch: &BranchName,
) -> Result<Option<String>, Failure> {
    let bare = layout.repo_bare(repo);
    let bare = bare.as_path();
    {
        // Held only for the fetch: the rest of promote must not run under it.
        let _lock = pull::lock_repo(layout, repo)
            .map_err(|reason| Failure::failed("repo.refresh_lock_failed", reason))?;
        git.fetch(bare)?;
    }
    if git
        .list_branches(bare)?
        .iter()
        .any(|local| local == branch.as_str())
    {
        return Ok(None);
    }
    // An absent tracking ref is `Err`, the same reading `hall doctor` uses.
    Ok(git
        .revision_commit(bare, &format!("refs/remotes/origin/{branch}"))
        .ok())
}

/// Where the feature's branch comes from. A branch git already has locally
/// is adopted as it stands; otherwise, unless the worktree is already there,
/// the remote is fetched and consulted.
pub(super) fn resolve_branch_origin(
    git: &impl git::Git,
    (layout, bare, local_branches, worktree_present): (&Layout, &camino::Utf8Path, &[String], bool),
    branch: &BranchName,
    repo: &RepoName,
    warnings: &mut Vec<Warning>,
) -> Result<BranchOrigin, Failure> {
    if local_branches
        .iter()
        .any(|existing| existing == branch.as_str())
    {
        Ok(BranchOrigin::Local)
    } else if worktree_present {
        Ok(branch_origin(git, bare, local_branches, branch.as_str())?)
    } else {
        adopt_remote_branch(git, layout, bare, branch, repo, warnings)
    }
}

/// Find out, after a fetch, whether `branch` is to be adopted from `origin`.
/// The local branch is then created by `setup_or_adopt_branch`, tracking
/// `origin/<branch>`. A fetch that fails (offline, the remote gone) is a
/// warning and promotion goes on with the tracking ref as the last fetch left
/// it — adopted and flagged as unverified when it exists, otherwise off the
/// base: a local verb must keep working without the network.
pub(super) fn adopt_remote_branch(
    git: &impl git::Git,
    layout: &Layout,
    bare: &camino::Utf8Path,
    branch: &BranchName,
    repo: &RepoName,
    warnings: &mut Vec<Warning>,
) -> Result<BranchOrigin, Failure> {
    match remote_branch_to_adopt(git, layout, repo, branch) {
        Ok(Some(_)) => Ok(BranchOrigin::Remote),
        Ok(None) => Ok(BranchOrigin::Created),
        Err(failure) => {
            let local = git.list_branches(bare)?;
            let origin = branch_origin(git, bare, &local, branch.as_str())?;
            let outcome = if origin == BranchOrigin::Remote {
                format!(
                    "adopted `origin/{branch}` from the last fetch; it may have been deleted \
                     or moved upstream since"
                )
            } else {
                "the branch was created off its base".to_owned()
            };
            warnings.push(Warning::new(
                "feature.remote_fetch_failed",
                repo.as_str(),
                format!(
                    "could not fetch `{repo}` to look for `{branch}` on its remote, so {outcome}: {}",
                    failure.what
                ),
            ));
            Ok(origin)
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/feature/promote_remote.rs"]
mod tests;
