use std::collections::HashSet;

use camino::{Utf8Path, Utf8PathBuf};
use unicode_normalization::UnicodeNormalization;

use crate::infra::fs;

use super::super::Error;
use super::{decode_refs, git, run};

pub(crate) fn has_stash(git_dir: &Utf8Path) -> Result<bool, Error> {
    let refs = read_checked(&git().arg("--git-dir").arg(git_dir.as_str()).args([
        "for-each-ref",
        "--format=%(refname)",
        "refs/stash",
    ]))?;
    Ok(refs.lines().any(|name| name == "refs/stash"))
}

pub(crate) fn local_tags(git_dir: &Utf8Path) -> Result<Vec<(String, String)>, Error> {
    let command = git().arg("--git-dir").arg(git_dir.as_str()).args([
        "for-each-ref",
        "--format=%(refname)%09%(objectname)",
        "refs/tags",
    ]);
    let output = crate::infra::proc::capture_raw(&command)?;
    if !output.status.success() || !output.stderr.is_empty() {
        let diagnostic = crate::infra::proc::Output::from(output).diagnostic();
        return Err(Error::Refused {
            command: command.display(),
            detail: diagnostic,
        });
    }
    decode_refs(&command, &output.stdout)?
        .lines()
        .map(|line| {
            line.split_once('\t')
                .map(|(name, oid)| (name.to_owned(), oid.to_owned()))
                .ok_or_else(|| Error::Refused {
                    command: command.display(),
                    detail: format!("invalid tag record: {line}"),
                })
        })
        .collect()
}

// Git can report broken refs or unreadable paths on stderr with a successful exit.
fn read_checked(command: &crate::infra::proc::Command) -> Result<String, Error> {
    let output = crate::infra::proc::capture(command)?;
    if output.success() && output.stderr.is_empty() {
        Ok(output.stdout)
    } else {
        Err(Error::Refused {
            command: command.display(),
            detail: output.diagnostic(),
        })
    }
}

pub(crate) fn has_hidden_index_entries(path: &Utf8Path) -> Result<bool, Error> {
    let entries =
        read_checked(
            &git()
                .cwd(path)
                .args(["ls-files", "-v", "-z", "--recurse-submodules"]),
        )?;
    // -v lowercases assume-unchanged entries. Skip-worktree entries use S.
    Ok(entries.split_terminator('\0').any(|entry| {
        entry.starts_with('S') || entry.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
    }))
}

/// `git -C <worktree> status --porcelain` — whether the worktree holds
/// uncommitted changes.
///
/// Porcelain output is empty exactly when the worktree is clean, so the
/// boolean is the non-emptiness of the captured stdout. Untracked files count
/// as dirty — a push does not carry them, and the preview saying "clean" while
/// `git status` disagrees would be a lie the human acts on.
pub(crate) fn worktree_dirty(path: &Utf8Path) -> Result<bool, Error> {
    let stdout = read_checked(
        &git()
            .cwd(path)
            .arg("--no-optional-locks")
            .arg("status")
            .arg("--porcelain")
            .arg("--untracked-files=normal")
            .arg("--ignore-submodules=none"),
    )?;
    Ok(!stdout.is_empty())
}

/// `git -C <worktree> status --porcelain -z --untracked-files=all` — every
/// path in the worktree that diverges from its last commit, as
/// worktree-relative paths. Tracked edits and untracked files alike, which is
/// the difference that matters to the caller: a file created during a run is
/// untracked and invisible to `git diff`.
///
/// `-z` rather than the default line format because the default *quotes* any
/// path holding a space or a non-ASCII byte, and a quoted path is one the
/// caller would have to unquote correctly before deciding whether a write
/// contract covers it. Whether a write is refused must not hinge on getting
/// an escaping dialect right; NUL-separated records need no quoting at all.
///
/// `--untracked-files=all` rather than the default `normal`, which collapses
/// a new directory into the directory name alone — one entry standing for any
/// number of files, none of them named.
///
/// A rename emits two records, the new path then the original. Both are
/// returned: both are writes, since the file at the old path is gone.
///
/// A new file that is only another way to write a tracked name is not listed:
/// see [`respelled`].
pub(crate) fn changed_paths(path: &Utf8Path) -> Result<Vec<Utf8PathBuf>, Error> {
    let stdout = run(&git()
        .cwd(path)
        .arg("--no-optional-locks")
        .arg("status")
        .arg("--porcelain")
        .arg("-z")
        .arg("--untracked-files=all"))?;
    let untracked = stdout
        .split('\0')
        .filter_map(|record| record.strip_prefix("?? "))
        .collect::<Vec<_>>();
    let known = respelled(path, &untracked)?;
    let records = stdout
        .split('\0')
        .filter(|record| {
            record
                .strip_prefix("?? ")
                .is_none_or(|path| !known.contains(path))
        })
        .collect::<Vec<_>>();
    Ok(parse_status_z(&records.join("\0")))
}

/// Which of `paths`, that git says are not in the index of `worktree`, are
/// another way to write a path that is: the same entry of the disk, under a name
/// that differs only in how an accent is written, or in case. The names are
/// compared too because a hard link is also the same entry.
///
/// A Mac takes the two ways to write an accent for one name, and git compares
/// the text: it would list such a file as new for good, and sending it would
/// give other machines two files. Only names beyond ASCII can differ that way,
/// so without one among `paths` git is not run.
pub(crate) fn respelled<'a>(
    worktree: &Utf8Path,
    paths: &[&'a str],
) -> Result<HashSet<&'a str>, Error> {
    let asked = paths
        .iter()
        .copied()
        .filter(|path| !path.is_ascii())
        .collect::<Vec<_>>();
    if asked.is_empty() {
        return Ok(HashSet::new());
    }
    // What cannot be inspected, such as a path through a file, is not there.
    let entry = |path: &str| fs::entry_id(&worktree.join(path)).ok().flatten();
    let tracked = run(&git().cwd(worktree).arg("ls-files").arg("-z"))?;
    let entries = tracked
        .split('\0')
        .filter(|path| !path.is_ascii())
        .filter_map(|path| Some((entry(path)?, folded(path))))
        .collect::<HashSet<_>>();
    Ok(asked
        .into_iter()
        .filter(|path| entry(path).is_some_and(|id| entries.contains(&(id, folded(path)))))
        .collect())
}

/// `path` with its accents and its case written one way.
pub(crate) fn folded(path: &str) -> String {
    path.nfc().collect::<String>().to_lowercase()
}

/// The paths named by `git status --porcelain -z` output.
///
/// Each record is `XY<space><path>`: two status columns, then the path. A
/// record whose first column is `R` or `C` (rename, copy) is followed by a
/// second record carrying the origin path, which is taken as well.
fn parse_status_z(stdout: &str) -> Vec<Utf8PathBuf> {
    let mut paths = Vec::new();
    let mut records = stdout.split('\0').filter(|record| !record.is_empty());
    while let Some(record) = records.next() {
        let mut columns = record.chars();
        let (Some(index_status), Some(_worktree_status)) = (columns.next(), columns.next()) else {
            continue;
        };
        let entry = columns.as_str().trim_start();
        if entry.is_empty() {
            continue;
        }
        paths.push(Utf8PathBuf::from(entry));
        if matches!(index_status, 'R' | 'C')
            && let Some(origin) = records.next()
        {
            paths.push(Utf8PathBuf::from(origin));
        }
    }
    paths
}

/// `git -C <worktree> rev-parse HEAD` — the commit the worktree's branch is
/// on right now.
///
/// The fixed point the write-contract audit takes its post-run diff against.
/// The audit's other oracle, [`changed_paths`], reports divergence from the
/// *current* commit, so a `git commit` empties it — the run's writes are
/// still on the branch, but nothing diverges from HEAD any more. Recording
/// where HEAD was before the child started is what makes the committed half
/// of a run visible at all; see [`paths_committed_since`].
pub(crate) fn head_commit(path: &Utf8Path) -> Result<String, Error> {
    let command = git().cwd(path).arg("rev-parse").arg("HEAD");
    let stdout = run(&command)?;
    let sha = stdout.trim();
    if sha.is_empty() {
        return Err(Error::Refused {
            command: format!("git -C {path} rev-parse HEAD"),
            detail: "expected a commit id, got nothing".to_owned(),
        });
    }
    Ok(sha.to_owned())
}

/// `git -C <worktree> diff --name-only -z <since> HEAD` — every path whose
/// content differs between the commit `since` and the worktree's current
/// commit.
///
/// A *tree* comparison, not a walk of the commits between them, which is the
/// property that matters: it answers the same way whether the run committed
/// once, committed ten times, amended, rebased, reset, or switched the
/// worktree onto another branch entirely. Any of those leave `since` and
/// `HEAD` as two commits with a diff, and none of them are reachable through
/// the reflog reasoning a commit walk would need.
///
/// `-z` for the same reason [`changed_paths`] uses it: the default format
/// quotes any path holding a space or a non-ASCII byte, and whether a write
/// contract covers a path must not hinge on unquoting it correctly.
pub(crate) fn paths_committed_since(
    path: &Utf8Path,
    since: &str,
) -> Result<Vec<Utf8PathBuf>, Error> {
    let stdout = run(&git()
        .cwd(path)
        .arg("diff")
        .arg("--name-only")
        .arg("-z")
        .arg(since)
        .arg("HEAD"))?;
    Ok(stdout
        .split('\0')
        .filter(|record| !record.is_empty())
        .map(Utf8PathBuf::from)
        .collect())
}

/// `git -C <worktree> diff --name-only --no-renames -z <base>...HEAD` — every
/// path the worktree's branch changed since it forked from `base`.
///
/// `-z` for the reason [`changed_paths`] has it. `--no-renames` so a moved file
/// names its old path too: a caller asking whether the branch's changes are
/// already upstream must look at the path the branch emptied as well.
pub(crate) fn paths_changed_since_fork(
    path: &Utf8Path,
    base: &str,
) -> Result<Vec<Utf8PathBuf>, Error> {
    let stdout = run(&git()
        .cwd(path)
        .arg("diff")
        .arg("--name-only")
        .arg("--no-renames")
        .arg("-z")
        .arg(format!("{base}...HEAD")))?;
    Ok(stdout
        .split('\0')
        .filter(|record| !record.is_empty())
        .map(Utf8PathBuf::from)
        .collect())
}

/// `git show <commit> --format= | git patch-id --stable` — the stable
/// patch-id of one commit's diff.
///
/// Patch-id fingerprints "the same change" across authorship, message, and
/// rebase, so it is how a commit re-landed upstream under a new identity is
/// recognised. The `--format=` drops the commit header and keeps only the
/// diff, which is what `patch-id` hashes.
pub(crate) fn commit_patch_id(worktree: &Utf8Path, commit: &str) -> Result<String, Error> {
    let diff = run(&git().cwd(worktree).arg("show").arg("--format=").arg(commit))?;
    patch_id_of(worktree, &diff)
}

/// `git diff <base> <tip> | git patch-id --stable` — the stable patch-id of
/// the cumulative diff between two revisions.
///
/// The squash-shaped counterpart to [`commit_patch_id`]: it fingerprints a
/// *range* of commits as one change, which is what a squash-merged re-landing
/// of several local commits looks like upstream.
pub(crate) fn diff_patch_id(worktree: &Utf8Path, base: &str, tip: &str) -> Result<String, Error> {
    let diff = run(&git().cwd(worktree).arg("diff").arg(base).arg(tip))?;
    patch_id_of(worktree, &diff)
}

/// `git patch-id --stable`, fed `diff` on stdin — the hash in the first
/// column of its output.
fn patch_id_of(worktree: &Utf8Path, diff: &str) -> Result<String, Error> {
    let stdout = run(&git().arg("patch-id").arg("--stable").stdin(diff))?;
    let id = stdout.split_whitespace().next().unwrap_or_default();
    if id.is_empty() {
        return Err(Error::Refused {
            command: format!("git -C {worktree} patch-id --stable"),
            detail: format!("expected a patch-id, got `{stdout}`"),
        });
    }
    Ok(id.to_owned())
}
