//! The worktree's files: ignore rules, the diff against a commit, and the
//! index.

use camino::{Utf8Path, Utf8PathBuf};

use crate::git::{Error, WorktreeDiff};

use super::{open, resolve};

/// Whether git ignores `path` inside the worktree at `worktree` according to
/// its `.gitignore` rules and git attributes.
pub(crate) fn is_path_ignored(worktree: &Utf8Path, path: &Utf8Path) -> Result<bool, Error> {
    let repository = open(worktree)?;
    repository
        .is_path_ignored(path.as_std_path())
        .map_err(|source| Error::Refused {
            command: format!("git -C {worktree} check-ignore {path}"),
            detail: source.message().to_owned(),
        })
}

/// Differences between a base commit's tree (or empty tree if `since_commit` is `None`)
/// and the current working directory, including untracked files.
pub(crate) fn diff_worktree_files(
    worktree: &Utf8Path,
    since_commit: Option<&str>,
) -> Result<WorktreeDiff, Error> {
    let repository = open(worktree)?;

    let base_tree = if let Some(commit_ref) = since_commit {
        let oid = resolve(&repository, worktree, commit_ref)?;
        let commit = repository
            .find_commit(oid)
            .map_err(|source| Error::Refused {
                command: format!("git -C {worktree} cat-file commit {oid}"),
                detail: source.message().to_owned(),
            })?;
        Some(commit.tree().map_err(|source| Error::Refused {
            command: format!("git -C {worktree} rev-parse {oid}^{{tree}}"),
            detail: source.message().to_owned(),
        })?)
    } else {
        None
    };

    let mut diff_opts = git2::DiffOptions::new();
    diff_opts.include_untracked(true);
    diff_opts.recurse_untracked_dirs(true);

    let diff = repository
        .diff_tree_to_workdir_with_index(base_tree.as_ref(), Some(&mut diff_opts))
        .map_err(|source| Error::Refused {
            command: format!("git -C {worktree} diff"),
            detail: source.message().to_owned(),
        })?;

    let mut modified_or_added = Vec::new();
    let mut deleted = Vec::new();
    let mut seen_added = std::collections::HashSet::new();
    let mut seen_deleted = std::collections::HashSet::new();

    // Iterating deltas directly, unlike `Diff::foreach`, never loads blob
    // contents for binary detection, which dominated the call's cost.
    for delta in diff.deltas() {
        match delta.status() {
            git2::Delta::Deleted => {
                if let Some(path) = delta.old_file().path()
                    && let Some(utf8) = Utf8Path::from_path(path)
                    && seen_deleted.insert(utf8.to_path_buf())
                {
                    deleted.push(utf8.to_path_buf());
                }
            }
            git2::Delta::Renamed => {
                if let Some(old_path) = delta.old_file().path()
                    && let Some(utf8) = Utf8Path::from_path(old_path)
                    && seen_deleted.insert(utf8.to_path_buf())
                {
                    deleted.push(utf8.to_path_buf());
                }
                if let Some(new_path) = delta.new_file().path()
                    && let Some(utf8) = Utf8Path::from_path(new_path)
                    && !repository.is_path_ignored(new_path).unwrap_or(false)
                    && seen_added.insert(utf8.to_path_buf())
                {
                    modified_or_added.push(utf8.to_path_buf());
                }
            }
            git2::Delta::Added
            | git2::Delta::Modified
            | git2::Delta::Untracked
            | git2::Delta::Typechange
            | git2::Delta::Copied => {
                if let Some(new_path) = delta.new_file().path()
                    && let Some(utf8) = Utf8Path::from_path(new_path)
                    && !repository.is_path_ignored(new_path).unwrap_or(false)
                    && seen_added.insert(utf8.to_path_buf())
                {
                    modified_or_added.push(utf8.to_path_buf());
                }
            }
            _ => {}
        }
    }

    Ok(WorktreeDiff {
        modified_or_added,
        deleted,
    })
}

/// Every file currently tracked in the repository index, sorted.
pub(crate) fn tracked_files(worktree: &Utf8Path) -> Result<Vec<Utf8PathBuf>, Error> {
    let repository = open(worktree)?;
    let index = repository.index().map_err(|source| Error::Refused {
        command: format!("git -C {worktree} status"),
        detail: source.message().to_owned(),
    })?;

    let mut paths = Vec::with_capacity(index.len());
    for entry in index.iter() {
        // Skip directory / tree / submodule entries if any; regular file, executable, symlink
        let path_str = match std::str::from_utf8(&entry.path) {
            Ok(s) => s,
            Err(_) => continue,
        };
        paths.push(Utf8PathBuf::from(path_str));
    }
    paths.sort();
    Ok(paths)
}
