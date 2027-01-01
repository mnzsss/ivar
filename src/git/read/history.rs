//! Commits and branches: listing, ancestry, divergence, and what a path held
//! in a commit.

use camino::Utf8Path;

use crate::git::{BlobEvidence, CommitInfo, Divergence, Error};
use crate::infra::hash;

use super::{open, resolve};

/// Every local branch in the repository at `git_dir`, without the
/// `refs/heads/` prefix, sorted lexically.
///
/// Reads the real refs, not `HEAD`, so a repository whose default branch has
/// no commits yet still answers — with an empty list, since an unborn branch
/// has no ref for `list_branches` to find. Sorted because git2 iterates in
/// an unspecified order and every caller renders a list.
pub(crate) fn list_branches(git_dir: &Utf8Path) -> Result<Vec<String>, Error> {
    let mut branches = branch_names(git_dir, git2::BranchType::Local, false)?;
    branches.sort();
    Ok(branches)
}

pub(crate) fn list_branches_strict(git_dir: &Utf8Path) -> Result<Vec<String>, Error> {
    let mut branches = branch_names(git_dir, git2::BranchType::Local, true)?;
    branches.sort();
    Ok(branches)
}

/// Every remote-tracking branch of `origin` in `git_dir`,
/// without the `refs/remotes/origin/` prefix, sorted lexically. The symbolic
/// `origin/HEAD` is not a branch and is skipped.
pub(crate) fn list_origin_branches(git_dir: &Utf8Path) -> Result<Vec<String>, Error> {
    let mut branches: Vec<String> = branch_names(git_dir, git2::BranchType::Remote, false)?
        .into_iter()
        .filter_map(|name| name.strip_prefix("origin/").map(str::to_owned))
        .filter(|name| name != "HEAD")
        .collect();
    branches.sort();
    Ok(branches)
}

/// The UTF-8 names of the branches of `kind`, in git2's order.
///
/// A name that is not valid UTF-8 is skipped: no `BranchName` can hold it, so
/// it can never be the feature's branch, and one odd ref must not hide every
/// other branch in the repository.
fn branch_names(
    git_dir: &Utf8Path,
    kind: git2::BranchType,
    strict: bool,
) -> Result<Vec<String>, Error> {
    let repository = open(git_dir)?;
    let refused = |source: git2::Error| {
        Error::refused_without_command(
            Some(git_dir),
            format!("list branches in {git_dir}"),
            source.message(),
        )
    };

    let mut names = Vec::new();
    for branch in repository.branches(Some(kind)).map_err(refused)? {
        let (branch, _) = branch.map_err(refused)?;
        match branch.name() {
            Ok(Some(name)) => names.push(name.to_owned()),
            Ok(None) if strict => {
                return Err(Error::NotUtf8 {
                    display: String::from_utf8_lossy(branch.name_bytes().map_err(refused)?)
                        .into_owned(),
                });
            }
            Err(error) if strict => return Err(refused(error)),
            Ok(None) | Err(_) => {}
        }
    }
    Ok(names)
}

/// Whether `ancestor` is an ancestor of `descendant` in the repository at
/// `git_dir` — `git merge-base --is-ancestor <ancestor> <descendant>`, through
/// `git2::Repository::graph_descendant_of`.
///
/// Both revisions must exist; a missing one is git's own refusal, surfaced as
/// [`Error::Refused`] with git's own sentence — never `Ok(false)`, which would
/// read as "not an ancestor" and hide that the revision was never there.
pub(crate) fn is_ancestor(
    git_dir: &Utf8Path,
    ancestor: &str,
    descendant: &str,
) -> Result<bool, Error> {
    let repository = open(git_dir)?;

    let ancestor_id = resolve(&repository, git_dir, ancestor)?;
    let descendant_id = resolve(&repository, git_dir, descendant)?;

    // `graph_descendant_of` does not consider a commit its own descendant,
    // but `git merge-base --is-ancestor` — the command this function's own
    // doc says it is — does: a commit is an ancestor of itself, exit 0. A
    // branch sitting exactly at its base's tip, with no commits of its own
    // (or freshly `rebase --onto`d there), hits this path, and reporting it
    // as "not an ancestor" would be a false "base moved" for a legitimate
    // state.
    if ancestor_id == descendant_id {
        return Ok(true);
    }

    repository
        .graph_descendant_of(descendant_id, ancestor_id)
        .map_err(|source| {
            Error::refused_without_command(
                Some(git_dir),
                format!("git -C {git_dir} merge-base --is-ancestor {ancestor} {descendant}"),
                source.message(),
            )
        })
}

/// The commit id `revision` names in the repository at `git_dir` —
/// `git rev-parse <revision>`, through git2.
///
/// A revision that does not exist is [`Error::Refused`] with git's own
/// sentence, never `Ok` — receipt freshness reads the child branch's tip and
/// must distinguish "branch moved" from "branch never existed".
pub(crate) fn revision_commit(git_dir: &Utf8Path, revision: &str) -> Result<String, Error> {
    let repository = open(git_dir)?;
    let id = resolve(&repository, git_dir, revision)?;
    Ok(id.to_string())
}

/// Resolve an exact reference name without revision shorthand or fallback.
pub(crate) fn ref_commit(git_dir: &Utf8Path, reference: &str) -> Result<String, Error> {
    let repository = open(git_dir)?;
    repository
        .find_reference(reference)
        .and_then(|reference| reference.peel_to_commit())
        .map(|commit| commit.id().to_string())
        .map_err(|source| {
            Error::refused_without_command(
                Some(git_dir),
                format!("git -C {git_dir} show-ref --verify {reference}"),
                source.message(),
            )
        })
}

/// The commit both `a` and `b` descend from — `git merge-base <a> <b>`,
/// through git2.
///
/// Either revision must exist; a missing one is [`Error::Refused`] with git's
/// own sentence.
pub(crate) fn merge_base(git_dir: &Utf8Path, a: &str, b: &str) -> Result<String, Error> {
    let repository = open(git_dir)?;
    let a_id = resolve(&repository, git_dir, a)?;
    let b_id = resolve(&repository, git_dir, b)?;

    let base = repository.merge_base(a_id, b_id).map_err(|source| {
        Error::refused_without_command(
            Some(git_dir),
            format!("git -C {git_dir} merge-base {a} {b}"),
            source.message(),
        )
    })?;
    Ok(base.to_string())
}

/// How `local` and `remote` diverge in the repository at `git_dir`.
///
/// `local_only` is the commits reachable from `local` and not from `remote`;
/// `remote_only` the mirror image. Both lists are newest-first, in git's own
/// walk order.
pub(crate) fn divergence(
    git_dir: &Utf8Path,
    local: &str,
    remote: &str,
) -> Result<Divergence, Error> {
    let repository = open(git_dir)?;
    let local_id = resolve(&repository, git_dir, local)?;
    let remote_id = resolve(&repository, git_dir, remote)?;

    let local_only = commits_in(&repository, git_dir, local_id, remote_id)?;
    let remote_only = commits_in(&repository, git_dir, remote_id, local_id)?;

    Ok(Divergence {
        local_only,
        remote_only,
    })
}

/// Every commit reachable from `tip` and not from `base`, newest-first.
fn commits_in(
    repository: &git2::Repository,
    git_dir: &Utf8Path,
    tip: git2::Oid,
    base: git2::Oid,
) -> Result<Vec<CommitInfo>, Error> {
    let mut walk = repository
        .revwalk()
        .map_err(|source| Error::NotARepository {
            path: git_dir.to_path_buf(),
            detail: source.message().to_owned(),
        })?;
    walk.push(tip).map_err(|source| {
        Error::refused_without_command(
            Some(git_dir),
            format!("git -C {git_dir} rev-list --oneline {tip}.."),
            source.message(),
        )
    })?;
    walk.hide(base).map_err(|source| {
        Error::refused_without_command(
            Some(git_dir),
            format!("git -C {git_dir} rev-list --oneline ..{base}"),
            source.message(),
        )
    })?;

    let mut commits = Vec::new();
    for id in walk {
        let id = id.map_err(|source| {
            Error::refused_without_command(
                Some(git_dir),
                format!("git -C {git_dir} rev-list --oneline {tip}..{base}"),
                source.message(),
            )
        })?;
        let commit = repository
            .find_commit(id)
            .map_err(|source| Error::NotARepository {
                path: git_dir.to_path_buf(),
                detail: source.message().to_owned(),
            })?;
        let subject = commit
            .summary()
            .map_err(|source| {
                Error::refused_without_command(
                    Some(git_dir),
                    format!("git -C {git_dir} log --format=%s {id}"),
                    source.message(),
                )
            })?
            .unwrap_or("")
            .to_owned();
        commits.push(CommitInfo {
            sha: id.to_string(),
            subject,
        });
    }
    Ok(commits)
}

/// What `path` held in `commit`, in the repository at `worktree`.
///
/// Reads the commit's *tree*, not the index and not the worktree, which is
/// what makes the answer stable across everything a run can do to HEAD:
/// commit, amend, reset, rebase, or switch branches. The starting commit still
/// exists, and it still holds what it held.
///
/// `Ok(None)` for a path the tree has nothing at, and for one that names
/// anything other than a blob — a directory or a submodule gitlink. Neither is
/// a file a receipt describes, and neither is reachable from the path sets
/// that feed this (`git status` and `git diff --name-only` name blobs).
///
/// The hash is SHA-256 of the blob's bytes, not git's own object id, so it
/// compares equal to a hash taken over the same path in the worktree. For a
/// symlink the blob's bytes are the link target — the same convention
/// `PathEvidence::symlink` records on the domain side.
pub(crate) fn path_at_commit(
    worktree: &Utf8Path,
    commit: &str,
    path: &Utf8Path,
) -> Result<Option<BlobEvidence>, Error> {
    let repository = open(worktree)?;
    let id = resolve(&repository, worktree, commit)?;

    let tree = repository
        .find_commit(id)
        .and_then(|commit| commit.tree())
        .map_err(|source| {
            Error::refused_without_command(
                Some(worktree),
                format!("git -C {worktree} cat-file -p {commit}^{{tree}}"),
                source.message(),
            )
        })?;

    let entry = match tree.get_path(path.as_std_path()) {
        Ok(entry) => entry,
        // The one error that is an answer rather than a failure: git reports a
        // path the tree does not hold as `NotFound`, and "nothing was there"
        // is exactly the baseline an added file needs.
        Err(source) if source.code() == git2::ErrorCode::NotFound => return Ok(None),
        Err(source) => {
            return Err(Error::refused_without_command(
                Some(worktree),
                format!("git -C {worktree} cat-file -p {commit}:{path}"),
                source.message(),
            ));
        }
    };

    if entry.kind() != Some(git2::ObjectType::Blob) {
        return Ok(None);
    }

    let blob = repository.find_blob(entry.id()).map_err(|source| {
        Error::refused_without_command(
            Some(worktree),
            format!("git -C {worktree} cat-file blob {}", entry.id()),
            source.message(),
        )
    })?;

    Ok(Some(BlobEvidence {
        // `filemode` is `i32` in git2 and every real value (`100644`,
        // `100755`, `120000`) fits a `u32`. A negative one would be a libgit2
        // bug, not a repository state, so it reads as 0 rather than panicking
        // in the middle of an audit.
        mode: u32::try_from(entry.filemode()).unwrap_or(0),
        sha256: hash::bytes(blob.content()),
    }))
}
