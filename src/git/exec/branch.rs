use camino::Utf8Path;

use super::super::Error;
use super::commit::marked;
use super::{git, run};

/// `git -C <worktree> merge --ff-only FETCH_HEAD`.
///
/// Advances the worktree's checked-out branch (and its files) to the tip the
/// preceding [`super::fetch_branch`] landed in `FETCH_HEAD`. Non-zero when the
/// branches diverged — "cannot fast-forward" — which the caller reports as
/// skipped, never as a batch abort.
pub(crate) fn fast_forward(worktree: &Utf8Path) -> Result<(), Error> {
    run(&git()
        .cwd(worktree)
        .arg("merge")
        .arg("--ff-only")
        .arg("FETCH_HEAD"))?;
    Ok(())
}

/// `git -C <worktree> switch <branch>` — attach the worktree's `HEAD` to an
/// existing local branch. Refuses when the switch would lose local changes.
pub(crate) fn switch_branch(worktree: &Utf8Path, branch: &str) -> Result<(), Error> {
    // `--ignore-other-worktrees`: the bare repository's own `HEAD` names the
    // default branch but checks nothing out, and git would refuse over it.
    run(&git()
        .cwd(worktree)
        .arg("switch")
        .arg("--ignore-other-worktrees")
        .arg(branch))?;
    Ok(())
}

/// `git --git-dir <git_dir> branch <branch> <revision>` — create a branch at
/// an explicit revision in the bare repository. The temporary
/// `ivar-integrate/<feature>/<repo>` branches integration uses are created
/// here and deleted with [`delete_branch`] once their worktrees are gone.
pub(crate) fn create_branch(git_dir: &Utf8Path, branch: &str, revision: &str) -> Result<(), Error> {
    run(&git()
        .arg("--git-dir")
        .arg(git_dir.as_str())
        .arg("branch")
        .arg(branch)
        .arg(revision))?;
    Ok(())
}

/// `git --git-dir <git_dir> branch -D <branch>` — delete a branch. Used only
/// for the temporary `ivar-integrate/...` branches, after their worktrees
/// have been removed (git refuses to delete a checked-out branch, which is
/// the order's guardrail).
pub(crate) fn delete_branch(git_dir: &Utf8Path, branch: &str) -> Result<(), Error> {
    run(&git()
        .arg("--git-dir")
        .arg(git_dir.as_str())
        .arg("branch")
        .arg("-D")
        .arg(branch))?;
    Ok(())
}

/// `git -C <worktree> merge --no-ff -m <message> <source>` — a merge commit
/// with `message`, never a fast-forward. An explicit `-m` means git never
/// opens an editor.
pub(crate) fn merge_no_ff(worktree: &Utf8Path, source: &str, message: &str) -> Result<(), Error> {
    run(&git()
        .cwd(worktree)
        .arg("merge")
        .arg("--no-ff")
        .arg("-m")
        .arg(message)
        .arg(source))?;
    Ok(())
}

/// `git -C <worktree> merge --squash <source>` then `git -C <worktree>
/// commit -m <message>` — the squash strategy's two steps, since `--squash`
/// stages without committing.
/// # Why `--no-verify`
///
/// This commit lands on the default branch, which is exactly what the
/// protection hook refuses — so without this, protecting a repo would break
/// `ivar deliver` in that repo. `--no-verify` is written here, at the one call
/// site that commits onto a protected branch, rather than as an environment
/// marker the hook honours: an env var is readable and settable by anything
/// with a shell, which is the audience the hook exists to stop. An argument on
/// this one line is not.
pub(crate) fn squash_merge(worktree: &Utf8Path, source: &str, message: &str) -> Result<(), Error> {
    run(&git().cwd(worktree).arg("merge").arg("--squash").arg(source))?;
    run(&git()
        .cwd(worktree)
        .arg("commit")
        .arg("--no-verify")
        .arg("-m")
        .arg(message))?;
    Ok(())
}

/// `git -C <worktree> merge --ff-only --no-autostash <revision>` — advance the
/// checked-out branch (and its files) to `revision`. Refuses when the branch
/// diverged and cannot fast-forward.
///
/// `--no-autostash` because a person's `merge.autoStash = true` would stash an
/// edited file, advance, and re-apply it, leaving conflict markers in a file
/// they are editing. Git's own refusal ("would be overwritten") is better.
///
/// Git writes the files before it moves the branch, and a terminal sends Ctrl-C
/// to the whole process group: stopped in between, it would leave files half
/// written that look like edits of this machine. So it runs uninterrupted, and
/// `--quiet`, as whoever read its output may be gone before it ends.
///
/// Its filters and hooks cannot ask on the terminal there (see
/// [`crate::infra::proc::Command::uninterrupted`]). `ssh` retries such a read
/// forever, so it is told to ask a program that only fails.
pub(crate) fn fast_forward_to(worktree: &Utf8Path, revision: &str) -> Result<(), Error> {
    fast_forward_as(worktree, revision, None)
}

/// [`fast_forward_to`], with the movement of the branch named `reflog` in its
/// reflog.
pub(crate) fn fast_forward_as(
    worktree: &Utf8Path,
    revision: &str,
    reflog: Option<&str>,
) -> Result<(), Error> {
    let command = git()
        .uninterrupted()
        .env("SSH_ASKPASS", "false")
        .env("SSH_ASKPASS_REQUIRE", "force")
        .cwd(worktree);
    run(&marked(command, reflog)
        .arg("merge")
        .arg("--quiet")
        .arg("--ff-only")
        .arg("--no-autostash")
        .arg(revision))?;
    Ok(())
}

/// `git --git-dir <git_dir> rev-list --count <base>..<branch>` — how many
/// commits `branch` carries beyond `base`.
///
/// Both must exist; a missing revision is git's refusal, surfaced as
/// [`Error::Refused`] with git's own sentence.
pub(crate) fn commits_ahead(git_dir: &Utf8Path, base: &str, branch: &str) -> Result<u64, Error> {
    let command = git()
        .arg("--git-dir")
        .arg(git_dir.as_str())
        .arg("rev-list")
        .arg("--count")
        .arg(format!("{base}..{branch}"));
    let stdout = run(&command)?;
    let count = stdout.trim().parse::<u64>().map_err(|_| {
        Error::refused(&command, format!("expected a commit count, got `{stdout}`"))
    })?;
    Ok(count)
}

/// Whether `commit` (a full sha) lies on `from`'s first-parent history —
/// `git rev-list --first-parent --parents <commit>..<from>` ends at a commit
/// whose first parent is `commit`. A branch merged into `from` sits on a
/// second parent instead. `false` when `from` is `commit` itself or behind it.
pub(crate) fn first_parent_reaches(
    git_dir: &Utf8Path,
    from: &str,
    commit: &str,
) -> Result<bool, Error> {
    let stdout = run(&git()
        .arg("--git-dir")
        .arg(git_dir.as_str())
        .arg("rev-list")
        .arg("--first-parent")
        .arg("--parents")
        .arg(format!("{commit}..{from}")))?;
    let first_parent = stdout
        .lines()
        .last()
        .and_then(|line| line.split_whitespace().nth(1));
    Ok(first_parent == Some(commit))
}

/// `git log --format=%h%x00%B%x1e <base>..<branch>` — each commit's short
/// SHA and full message, newest first.
pub(crate) fn commit_messages(
    git_dir: &Utf8Path,
    base: &str,
    branch: &str,
) -> Result<Vec<(String, String)>, Error> {
    let command = git()
        .arg("--git-dir")
        .arg(git_dir.as_str())
        .arg("log")
        .arg("--format=%h%x00%B%x1e")
        .arg(format!("{base}..{branch}"));
    let stdout = run(&command)?;
    Ok(stdout
        .split('\x1e')
        .filter_map(|record| record.trim_start().split_once('\0'))
        .map(|(sha, message)| (sha.to_owned(), message.to_owned()))
        .collect())
}

/// `git -C <worktree> reset --hard <revision>` — move the checked-out branch
/// (and its files) to `revision`, discarding local commits beyond it.
///
/// Destructive by definition; the caller has verified the dropped commits are
/// duplicates of work landed elsewhere and that the worktree is clean. Runs
/// inside the worktree, like `fast_forward`.
pub(crate) fn reset_hard(worktree: &Utf8Path, revision: &str) -> Result<(), Error> {
    run(&git().cwd(worktree).arg("reset").arg("--hard").arg(revision))?;
    Ok(())
}

/// `git -C <worktree> rebase <branch>` — replay the worktree's checked-out
/// branch on top of `<branch>`.
///
/// A conflict stops the rebase and exits non-zero — [`run`] turns that into
/// [`Error::Refused`] with git's own stderr — and leaves the worktree in the
/// middle of the rebase. The caller decides what that means (abort and move
/// on, in `feature rebase`'s case); this function's job ends at reporting.
pub(crate) fn rebase_branch(worktree: &Utf8Path, branch: &str) -> Result<(), Error> {
    run(&git().cwd(worktree).arg("rebase").arg(branch))?;
    Ok(())
}

/// Replay the checked-out branch's commits beyond `upstream` onto `onto`.
pub(crate) fn rebase_branch_onto(
    worktree: &Utf8Path,
    onto: &str,
    upstream: &str,
) -> Result<(), Error> {
    run(&git()
        .cwd(worktree)
        .arg("rebase")
        .arg("--onto")
        .arg(onto)
        .arg(upstream))?;
    Ok(())
}

/// `git -C <worktree> rebase --abort` — abandon an in-progress rebase and
/// restore the branch to where it was before it started.
///
/// Refuses (non-zero) when no rebase is in progress — "no rebase in progress"
/// is git's own answer, surfaced as [`Error::Refused`].
pub(crate) fn abort_rebase(worktree: &Utf8Path) -> Result<(), Error> {
    run(&git().cwd(worktree).arg("rebase").arg("--abort"))?;
    Ok(())
}

/// `git -C <worktree> rebase --continue` — carry on after the conflicts of the
/// commit it stopped on were resolved and staged.
///
/// `GIT_EDITOR=true` because git reopens the commit message for editing here,
/// and a terminal nobody is watching would turn that into a hang.
pub(crate) fn continue_rebase(worktree: &Utf8Path) -> Result<(), Error> {
    run(&git()
        .cwd(worktree)
        .env("GIT_EDITOR", "true")
        .arg("rebase")
        .arg("--continue"))?;
    Ok(())
}

/// Record the resolved commit the rebase stopped on with `trailer`
/// (`Key: value`) added to its message, then carry on.
///
/// The commit is made here, by `git commit -C REBASE_HEAD`, which keeps the
/// replayed commit's author and message. `git rebase --continue` would make
/// it too, but it does not run the repository's hooks, and a hook that refuses
/// must be able to stop a commit nobody wrote by hand. A refusal is an
/// [`Error::Refused`] carrying the hook's words, and leaves the rebase stopped
/// with the resolution still staged.
pub(crate) fn continue_rebase_with_trailer(
    worktree: &Utf8Path,
    trailer: &str,
) -> Result<(), Error> {
    run(&git()
        .cwd(worktree)
        .env("GIT_EDITOR", "true")
        .arg("commit")
        .arg("--no-edit")
        .arg("--allow-empty-message")
        .arg("-C")
        .arg("REBASE_HEAD")
        .arg("--trailer")
        .arg(trailer))?;
    continue_rebase(worktree)
}

/// `git -C <worktree> rebase --skip` — drop the commit the rebase stopped on.
pub(crate) fn skip_rebase(worktree: &Utf8Path) -> Result<(), Error> {
    run(&git()
        .cwd(worktree)
        .env("GIT_EDITOR", "true")
        .arg("rebase")
        .arg("--skip"))?;
    Ok(())
}

/// `git --git-dir <git_dir> branch -m <from> <to>` — relabel a local branch.
///
/// A metadata-only ref rename: it relabels `refs/heads/<from>` to
/// `refs/heads/<to>` and updates any worktree's symbolic `HEAD` that pointed
/// at `from`, touching no worktree's index or working tree. Refuses
/// (`Error::Refused`) when `from` does not exist or `to` already does.
pub(crate) fn rename_branch(git_dir: &Utf8Path, from: &str, to: &str) -> Result<(), Error> {
    run(&git()
        .arg("--git-dir")
        .arg(git_dir.as_str())
        .arg("branch")
        .arg("-m")
        .arg(from)
        .arg(to))?;
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/unit/git/branch.rs"]
mod tests;
