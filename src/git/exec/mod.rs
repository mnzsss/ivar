//! Mutations and anything touching a remote, through the `git` binary.
//!
//! ADR-0001 §3: reads go through `git2`, writes and network go through the
//! binary. Two reasons, both from measured failure rather than taste — the
//! worst bug in the closest prior art was libgit2's SSH transport against a key
//! held in hardware, and `git worktree add` through the CLI produces a stock
//! layout, which is the cheapest way to keep a third-party git TUI working
//! against a hall.
//!
//! # Failing fast instead of hanging
//!
//! Every invocation here gets `GIT_TERMINAL_PROMPT=0` plus emptied askpass
//! hooks, and [`proc::capture`] gives it `/dev/null` for stdin. Together those
//! make git *refuse* rather than block when it wants a credential it does not
//! have. A blocked prompt is invisible behind a progress line, so it does not
//! read as "waiting for input" — it reads as a hang, and the user kills the
//! process without ever seeing the question.
//!
//! # What is deliberately not set
//!
//! `GIT_SSH_COMMAND` is left alone, even though forcing
//! `ssh -o BatchMode=yes -o ConnectTimeout=10` would make an unreachable host
//! give up sooner. Setting it would clobber a user's own `GIT_SSH_COMMAND` or
//! `core.sshCommand`, which is exactly the setting a corporate bastion or a
//! hardware key needs. Stdin being `/dev/null` already covers the case that
//! matters (no silent prompt); the rest is the user's network, and taking their
//! ssh configuration away to shorten a timeout is a bad trade.

mod branch;
mod clone;
mod commit;
mod conflict;
mod incoming;
mod remote;
mod snapshot;
mod status;
mod worktree;

pub(crate) use self::branch::{
    abort_rebase, commit_messages, commits_ahead, continue_rebase, continue_rebase_with_trailer,
    create_branch, delete_branch, fast_forward, fast_forward_as, fast_forward_to,
    first_parent_reaches, merge_no_ff, rebase_branch, rebase_branch_onto, rename_branch,
    reset_hard, skip_rebase, squash_merge, switch_branch,
};
pub(crate) use self::clone::{clone_bare, clone_bare_prefixed, ensure_remote_tracking};
pub(crate) use self::commit::{
    commit_all, commit_paths, commit_paths_as, stage_paths, staged_changes, tracked_changes,
};
pub(crate) use self::conflict::{blob_text, commit_info, conflicts, take_side};
pub(crate) use self::incoming::visit_incoming_files;
#[cfg(test)]
pub(crate) use self::remote::publish_remote_branch;
pub(crate) use self::remote::{
    delete_remote_branch, fetch, fetch_commit, origin_refs, pull_rebase, push, push_upstream,
    push_with_lease, remote_branch_tip,
};
pub(crate) use self::snapshot::FeatureRefs;
pub(crate) use self::status::{
    changed_paths, commit_patch_id, diff_patch_id, folded, has_hidden_index_entries, has_stash,
    head_commit, local_tags, paths_changed_since_fork, paths_committed_since, respelled,
    worktree_dirty,
};
pub(crate) use self::worktree::{
    add_detached_worktree, add_worktree, add_worktree_tracking_origin, create_branch_and_worktree,
    fetch_branch, list_worktrees, move_worktree, prune_worktrees, remove_worktree,
};

#[cfg(test)]
pub(crate) use self::{clone::REF_PREFIX_KEY, worktree::parse_worktree_list};

use camino::{Utf8Path, Utf8PathBuf};

use crate::infra::{fs, proc};

use super::Error;
use super::error::subcommand_at;

/// A `git` invocation with this module's fail-fast environment already applied.
///
/// Every command in this module starts here, so the discipline described in the
/// module doc comment cannot be forgotten at one call site. `protect` shares it
/// for the same reason: a second `Command::new("git")` anywhere in `git/` is a
/// second chance to forget the environment.
pub(super) fn git() -> proc::Command {
    proc::Command::new("git")
        // Refuse rather than prompt: a prompt nobody can see reads as a hang.
        .env("GIT_TERMINAL_PROMPT", "0")
        // Set-and-empty, not unset — that is how git is told to stop looking
        // for an askpass helper. See `infra::proc::Command::env`.
        .env("GIT_ASKPASS", "")
        .env("SSH_ASKPASS", "")
}

/// Run `command`, turning a non-zero exit into [`Error::Refused`] carrying
/// git's own stderr.
///
/// This is the one place a git exit code becomes an error. `infra::proc`
/// deliberately returns it as data; the translation belongs here, where "git
/// said no" is unambiguous, rather than in the general subprocess boundary
/// where it is not.
pub(super) fn run(command: &proc::Command) -> Result<String, Error> {
    let output = proc::capture(command)?;
    if output.success() {
        return Ok(output.stdout);
    }
    Err(refused(command, &output.diagnostic()))
}

/// [`run`] with a deadline, for the calls that reach a remote.
///
/// Both streams go to one scratch file, which is what lets a child that is
/// still running be killed at the deadline without a reader thread holding its
/// pipes open. The scratch file holds git's own words, so a failure carries
/// them as its `detail` exactly as [`run`] would — stderr and stdout interleaved
/// in the order git wrote them.
///
/// The default runner kills only the child. Repo-lock fetches use
/// [`run_with_deadline_group`], which stops their group on timeout on Linux.
/// An existing SSH ControlMaster is outside that group, and a newly started
/// persistent master detaches into its own session. Grouped fetches are outside
/// the terminal foreground group, so Ctrl-C reaches ivar; if ivar is killed
/// directly, the fetch can be orphaned until its deadline. Other platforms
/// retain child-only timeout handling.
pub(super) fn run_with_deadline(
    command: &proc::Command,
    deadline: std::time::Duration,
) -> Result<String, Error> {
    let log = tempfile::NamedTempFile::new().map_err(|source| {
        refused(
            command,
            &format!("could not create a scratch log: {source}"),
        )
    })?;
    let path = camino::Utf8Path::from_path(log.path())
        .ok_or_else(|| refused(command, "the scratch log's path is not valid UTF-8"))?;
    let finished = proc::to_log_with_deadline(command, path, deadline, &|_| false)?;
    finish_deadline(command, deadline, finished, log.path()).map(|bytes| decode_diagnostic(&bytes))
}

pub(super) fn run_with_deadline_group(
    command: &proc::Command,
    deadline: std::time::Duration,
) -> Result<String, Error> {
    run_with_deadline_group_raw(command, deadline).map(|bytes| decode_diagnostic(&bytes))
}

fn run_with_deadline_group_raw(
    command: &proc::Command,
    deadline: std::time::Duration,
) -> Result<Vec<u8>, Error> {
    let log = tempfile::NamedTempFile::new().map_err(|source| {
        refused(
            command,
            &format!("could not create a scratch log: {source}"),
        )
    })?;
    let path = camino::Utf8Path::from_path(log.path())
        .ok_or_else(|| refused(command, "the scratch log's path is not valid UTF-8"))?;
    let finished =
        proc::to_log_with_deadline_group(&command.clone().process_group(), path, deadline)?;
    finish_deadline(command, deadline, finished, log.path())
}

fn finish_deadline(
    command: &proc::Command,
    deadline: std::time::Duration,
    finished: proc::Finished,
    log_path: &std::path::Path,
) -> Result<Vec<u8>, Error> {
    let bytes = std::fs::read(log_path);
    if finished == proc::Finished::Exited(Some(0)) {
        return bytes
            .map_err(|error| refused(command, &format!("could not read scratch log: {error}")));
    }
    let text = bytes
        .map(|bytes| decode_diagnostic(&bytes))
        .unwrap_or_default();
    let detail = match finished {
        proc::Finished::Exited(_) if !text.is_empty() => text,
        proc::Finished::Exited(code) => code.map_or_else(
            || "killed by a signal".to_owned(),
            |code| format!("exited {code} with no output"),
        ),
        proc::Finished::TimedOut | proc::Finished::Stopped => format!(
            "timed out after {}s{}",
            deadline.as_secs(),
            if text.is_empty() {
                String::new()
            } else {
                format!(": {text}")
            }
        ),
    };
    Err(refused(command, &detail))
}

fn decode_diagnostic(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim_end().to_owned()
}

fn decode_refs<'a>(command: &proc::Command, bytes: &'a [u8]) -> Result<&'a str, Error> {
    std::str::from_utf8(bytes).map_err(|_| refused(command, "ref listing is not valid UTF-8"))
}

/// The refusal of `command`, naming the hook a `commit` or `merge` runs.
fn refused(command: &proc::Command, detail: &str) -> Error {
    let mut error = Error::refused(command, detail);
    if let Error::Refused {
        hook, hooks_dir, ..
    } = &mut error
        && let Some((name, dir)) = hook_of(command)
    {
        *hook = Some(name.to_owned());
        *hooks_dir = Some(dir.into_boxed_path());
    }
    error
}

/// The first executable hook `command` runs, and the folder that holds it.
/// `None` for anything but a `commit` or a `merge` that commits, for one that
/// stopped on conflicts, and when git cannot say where the hooks are: the
/// refusal then reads as any other.
fn hook_of(command: &proc::Command) -> Option<(&'static str, Utf8PathBuf)> {
    let arguments = command.arguments();
    let at = subcommand_at(command);
    let (global, rest) = arguments.split_at_checked(at)?;
    let (operation, options) = rest.split_first()?;
    let has = |flag: &str| options.iter().any(|option| option == flag);
    // `--no-verify` leaves only `prepare-commit-msg` running. `-n` means the
    // same to `commit`, but `--no-stat` to `merge`.
    let hooks: &[&'static str] = match operation.as_str() {
        "commit" if has("--no-verify") || has("-n") => &["prepare-commit-msg"],
        "commit" => &["pre-commit", "prepare-commit-msg", "commit-msg"],
        // Neither creates a commit.
        "merge" if has("--ff-only") || has("--squash") => return None,
        "merge" if has("--no-verify") => &["prepare-commit-msg"],
        "merge" => &["pre-merge-commit", "prepare-commit-msg", "commit-msg"],
        _ => return None,
    };
    let folder = command.working_dir()?;
    // The global options stay, so that `--git-dir` and `-c core.hooksPath`
    // answer here as they did for the refused command.
    let probe = |args: &[&str]| {
        let command = git().cwd(folder).args(global).args(args.iter().copied());
        proc::capture(&command).ok().filter(proc::Output::success)
    };
    // git stops on a conflict before it runs any hook.
    if !probe(&["ls-files", "--unmerged"])?.stdout.is_empty() {
        return None;
    }
    let output = probe(&["rev-parse", "--git-path", "hooks"])?;
    let dir = folder.join(output.stdout.trim_end_matches('\n'));
    let name = hooks
        .iter()
        .copied()
        .find(|name| is_executable(&dir.join(name)))?;
    Some((name, dir))
}

fn is_executable(path: &Utf8Path) -> bool {
    fs::is_file(path).unwrap_or(false)
        && fs::unix_mode(path).is_ok_and(|mode| mode.is_none_or(|mode| mode & 0o111 != 0))
}

#[cfg(test)]
#[path = "../../../tests/unit/git/exec.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/git/exec_refused.rs"]
mod refused_tests;
