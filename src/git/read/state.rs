//! The repository itself: whether one is there, its `HEAD`, its git
//! directory, its upstream and any operation left unfinished.

use camino::{Utf8Path, Utf8PathBuf};

use crate::git::{Error, Operation, RepoState, TargetState, Upstream};
use crate::infra::fs;

use super::open;

/// What is at `path`: a repository, something git does not recognise, or
/// nothing.
///
/// Exact, never a walk-up. `git2::Repository::open` does not search parent
/// directories (that is `discover`), and this module depends on that: `sync`
/// asks "is this worktree materialised?" about a specific directory, and a
/// walk-up answer would say yes for any empty directory inside a hall that
/// happens to be a git repository itself.
///
/// The `exists` check only runs when the path is *not* a repository, so the
/// steady-state answer costs one `Repository::open` and no extra `stat`.
pub(crate) fn target_state(path: &Utf8Path) -> Result<TargetState, Error> {
    if git2::Repository::open(path).is_ok() {
        return Ok(TargetState::Repository);
    }
    if fs::exists(path)? {
        return Ok(TargetState::Occupied);
    }
    Ok(TargetState::Absent)
}

/// The branch `HEAD` names in the repository at `git_dir`, without the
/// `refs/heads/` prefix.
///
/// Reads `HEAD` as a *symbolic* ref rather than resolving it to a commit, so a
/// repository whose default branch has no commits yet still answers. That is
/// not a corner case — `git clone --bare` of a repository created minutes ago
/// is exactly how a hall gets its first repo, and resolving would fail there
/// with "reference not found", which names the wrong problem.
pub(crate) fn head_branch(git_dir: &Utf8Path) -> Result<String, Error> {
    let repository = open(git_dir)?;

    let head = repository
        .find_reference("HEAD")
        .map_err(|source| Error::NotARepository {
            path: git_dir.to_path_buf(),
            detail: source.message().to_owned(),
        })?;

    // `symbolic_target` is fallible in git2 0.21 *and* optional, and the two
    // mean different things: `Err` is a ref name that is not valid UTF-8,
    // `Ok(None)` is a HEAD that points at a commit rather than a branch.
    // Collapsing them would report a detached HEAD for a repository that simply
    // has a branch named in some other encoding.
    let target = head
        .symbolic_target()
        .map_err(|source| Error::NotUtf8 {
            display: source.message().to_owned(),
        })?
        .ok_or_else(|| Error::DetachedHead {
            path: git_dir.to_path_buf(),
        })?;

    Ok(target
        .strip_prefix("refs/heads/")
        .unwrap_or(target)
        .to_owned())
}

/// The git administrative directory backing the worktree at `path`.
///
/// For a linked worktree this is `<bare>/worktrees/<name>/`, not the bare
/// repository. Bookkeeping written there has exactly the lifetime of the
/// worktree: `git worktree remove` takes it with it, so a rebuilt worktree
/// starts clean rather than inheriting a receipt describing a directory that no
/// longer exists.
pub(crate) fn worktree_git_dir(path: &Utf8Path) -> Result<Utf8PathBuf, Error> {
    let repository = open(path)?;
    let raw = repository.path().to_path_buf();

    Utf8PathBuf::from_path_buf(raw).map_err(|rejected| Error::NotUtf8 {
        display: rejected.to_string_lossy().into_owned(),
    })
}

/// Whether a rebase is in progress in the worktree at `path`.
pub(crate) fn is_rebase_in_progress(path: &Utf8Path) -> bool {
    if !path.exists() {
        return false;
    }
    let Ok(git_dir) = worktree_git_dir(path) else {
        return false;
    };
    git_dir.join("rebase-merge").exists() || git_dir.join("rebase-apply").exists()
}

/// The operation left unfinished in the worktree at `path`, if any: a merge
/// (`MERGE_HEAD`), a rebase (`rebase-merge/`, `rebase-apply/`) or a
/// cherry-pick (`CHERRY_PICK_HEAD`).
///
/// Looks in the worktree's own git directory, so a linked worktree answers for
/// itself and not for its siblings. A rebase wins when several are present,
/// because it is the one that detaches `HEAD`.
pub(crate) fn operation_in_progress(path: &Utf8Path) -> Option<Operation> {
    if is_rebase_in_progress(path) {
        return Some(Operation::Rebase);
    }
    let git_dir = worktree_git_dir(path).ok()?;
    if git_dir.join("MERGE_HEAD").exists() {
        return Some(Operation::Merge);
    }
    git_dir
        .join("CHERRY_PICK_HEAD")
        .exists()
        .then_some(Operation::CherryPick)
}

/// Where the repository at `path` stands: branch, upstream, ahead/behind, and
/// any unfinished [`Operation`].
///
/// A path that is not a repository is an answer ([`RepoState::not_a_repository`]),
/// not an error; the other callers of this module ask "is it one?" separately
/// and this one has to fold the question in.
///
/// An upstream that is configured but whose remote-tracking ref does not exist
/// yet — the branch of a freshly cloned empty remote — counts every commit as
/// ahead, which is exactly what a first push needs to be told.
pub(crate) fn repo_state(path: &Utf8Path) -> Result<RepoState, Error> {
    let Ok(repository) = git2::Repository::open(path) else {
        return Ok(RepoState::not_a_repository());
    };
    let refused = |source: git2::Error| {
        Error::refused_without_command(
            Some(path),
            format!("git -C {path} status"),
            source.message(),
        )
    };

    let head = repository.find_reference("HEAD").map_err(refused)?;
    let branch = head.symbolic_target().ok().flatten().map(|target| {
        target
            .strip_prefix("refs/heads/")
            .unwrap_or(target)
            .to_owned()
    });
    let mut state = RepoState {
        is_repository: true,
        branch,
        operation: operation_in_progress(path),
        upstream: None,
        ahead: 0,
        behind: 0,
    };
    let Some(branch) = state.branch.clone() else {
        return Ok(state);
    };
    let local_ref = format!("refs/heads/{branch}");
    state.upstream = upstream_of(&repository, &branch, &local_ref);
    let Some(upstream) = &state.upstream else {
        return Ok(state);
    };
    // An unborn branch has no commit to compare; nothing to push either.
    let Ok(local) = repository.refname_to_id(&local_ref) else {
        return Ok(state);
    };
    let tracking = format!("refs/remotes/{}", upstream.name);
    if let Ok(remote) = repository.refname_to_id(&tracking) {
        let (ahead, behind) = repository
            .graph_ahead_behind(local, remote)
            .map_err(refused)?;
        state.ahead = ahead;
        state.behind = behind;
    } else {
        let mut walk = repository.revwalk().map_err(refused)?;
        walk.push(local).map_err(refused)?;
        state.ahead = walk.count();
    }
    Ok(state)
}

/// `branch`'s upstream, from `branch.<name>.remote` and `branch.<name>.merge`.
/// `None` when either is missing, or when the upstream is the local repository
/// itself (`remote = .`), which a push cannot meaningfully target.
fn upstream_of(repository: &git2::Repository, branch: &str, local_ref: &str) -> Option<Upstream> {
    let config = repository.config().ok()?;
    let remote = config.get_string(&format!("branch.{branch}.remote")).ok()?;
    let branch_ref = config.get_string(&format!("branch.{branch}.merge")).ok()?;
    if remote == "." || remote.is_empty() || !branch_ref.starts_with("refs/heads/") {
        return None;
    }
    // Git's own mapping through the remote's fetch refspec, so a remote whose
    // refspec is not the default still names the right tracking ref.
    let tracking = repository.branch_upstream_name(local_ref).ok()?;
    let tracking = tracking
        .as_str()
        .ok()?
        .strip_prefix("refs/remotes/")?
        .to_owned();
    Some(Upstream {
        remote,
        branch_ref,
        name: tracking,
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/git/read_state.rs"]
mod tests;
