//! Default-worktree refresh for `ivar repo pull`: fetch, fast-forward, and
//! the setup re-run that follows a moved `HEAD`.

use super::*;
use crate::action::sync::run_setup_script;

use super::diagnosis::{diagnose_divergence, remote_ref, safe_to_reset};

/// Take the repo's exclusive refresh lock ([`Layout::repo_refresh_lock`]),
/// waiting for any other holder. Every fetch into the repo's bare clone runs
/// under it, so no two processes race on git's ref lock. The lock is released
/// when the returned file drops.
///
/// The wait has no timeout, and the flock blocks even for the same process.
/// After three seconds a waiter reports the recorded holder once. Never call
/// this while already holding the lock (for example, around [`refresh_default`]).
pub(crate) fn lock_repo(layout: &Layout, repo: &RepoName) -> Result<std::fs::File, String> {
    let lock_path = layout.repo_refresh_lock(repo);
    if let Some(parent) = lock_path.parent() {
        std::fs::create_dir_all(parent.as_std_path())
            .map_err(|error| format!("cannot create the refresh lock directory: {error}"))?;
    }
    let started = std::time::Instant::now();
    let mut reported = false;
    loop {
        match fs::try_lock_exclusive(&lock_path)
            .map_err(|error| format!("cannot take the refresh lock: {error}"))?
        {
            Some(mut file) => {
                use std::io::{Seek, SeekFrom, Write};
                let pid = std::process::id();
                let start = crate::infra::proc::start_time(pid).unwrap_or_else(|| "-".to_owned());
                let command = std::iter::once("ivar".to_owned())
                    .chain(std::env::args().skip(1).take(2))
                    .collect::<Vec<_>>()
                    .join("_");
                let timestamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                file.set_len(0)
                    .map_err(|error| format!("cannot record refresh lock holder: {error}"))?;
                file.seek(SeekFrom::Start(0))
                    .map_err(|error| format!("cannot record refresh lock holder: {error}"))?;
                writeln!(
                    file,
                    "pid={pid} start={start} command={command} timestamp={timestamp}"
                )
                .map_err(|error| format!("cannot record refresh lock holder: {error}"))?;
                return Ok(file);
            }
            None => {
                if !reported && started.elapsed() >= std::time::Duration::from_secs(3) {
                    reported = true;
                    let record =
                        std::fs::read_to_string(lock_path.as_std_path()).unwrap_or_default();
                    let parts = record.split_whitespace().collect::<Vec<_>>();
                    let pid = parts
                        .iter()
                        .find_map(|part| part.strip_prefix("pid=")?.parse::<u32>().ok());
                    let start = parts
                        .iter()
                        .find_map(|part| part.strip_prefix("start="))
                        .filter(|start| *start != "-");
                    let command = parts.iter().find_map(|part| part.strip_prefix("command="));
                    let timestamp = parts
                        .iter()
                        .find_map(|part| part.strip_prefix("timestamp="));
                    use std::io::Write;
                    let mut stderr = std::io::stderr().lock();
                    if let Some(pid) = pid {
                        if crate::infra::proc::is_alive(pid, start) {
                            let _ = writeln!(
                                stderr,
                                "waiting for {lock_path}: held by pid {pid} ({}) since {}",
                                command.unwrap_or("unknown_command").replace('_', " "),
                                timestamp.unwrap_or("unknown time")
                            );
                        } else {
                            let _ = writeln!(
                                stderr,
                                "waiting for {lock_path}: stale record for pid {pid} ({}) since {}",
                                command.unwrap_or("unknown_command").replace('_', " "),
                                timestamp.unwrap_or("unknown time")
                            );
                        }
                    } else {
                        let _ =
                            writeln!(stderr, "waiting for {lock_path}: holder record unavailable");
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
}

/// Fetch-and-fast-forward one repo's default-branch worktree.
///
/// The fetch runs *inside* the worktree (see [`Git::fetch_branch`] for why),
/// then the fast-forward advances it. A repo whose default worktree was never
/// materialised is `Failed` — the hall is out of line with `ivar.json`, and
/// `ivar sync` is the way back in line.
///
/// A default worktree that a session has read-only-guarded is temporarily made
/// writable for the duration of the git mutation and re-guarded after: git
/// cannot create files in a write-bit-cleared directory, and a checkout that
/// fails mid-merge would leave the branch advanced but the files missing.
///
/// Refreshes of the same repo are serialised across processes by an
/// exclusive lock ([`lock_repo`]) held from the guard lift to
/// the end of setup, so two runs never race on git's ref lock or on the
/// fast-forward. A blocked waiter reports the recorded holder after three
/// seconds; lock acquisition itself continues until the holder releases it.
///
/// `pub(crate)` because [`refresh_all`] — the Smart Fetch sweep — is a loop
/// around this same operation; the plan's "use the existing pull logic" is
/// literally this function.
pub(crate) fn refresh_default(
    git: &impl Git,
    layout: &Layout,
    repo: &Repo,
    diagnose: bool,
    resolve: bool,
) -> (PullStatus, Option<Entry>) {
    // Declared first so it drops last, after the guard and the setup.
    let _lock = match lock_repo(layout, repo.name()) {
        Ok(lock) => lock,
        Err(reason) => return (PullStatus::Failed { reason }, None),
    };
    let worktree = layout.repo_worktree(repo.name(), repo.default_branch());

    let _guard = match lift_and_fetch(git, &worktree, repo.default_branch(), || {
        "no default-branch worktree; run `ivar sync`".to_owned()
    }) {
        Ok(guard) => guard,
        Err(status) => return (status, None),
    };

    if let Err(status) = reattach_detached(git, &worktree, repo) {
        return (status, None);
    }

    let head_before = git.head_commit(&worktree).ok();

    let status = match git.fast_forward(&worktree) {
        Ok(()) => PullStatus::Refreshed,
        Err(error) => {
            let reason = format!("cannot fast-forward the default branch: {error}");
            let divergence = if diagnose || resolve {
                diagnose_divergence(git, &worktree, repo)
            } else {
                None
            };
            // Only `--resolve` gets the named blocker: it is the run that
            // tried to act and declined, so it is the run that owes an
            // explanation. A plain pull never offered to fix anything, and
            // its callers already assert git's own wording.
            match resolve.then(|| safe_to_reset(git, &worktree, repo)) {
                None => PullStatus::Skipped { reason, divergence },
                Some(Ok(())) => match git.reset_hard(&worktree, &remote_ref(repo)) {
                    Ok(()) => PullStatus::Resolved,
                    Err(reset_error) => PullStatus::Skipped {
                        reason: format!("{reason}; and could not resolve: {reset_error}"),
                        divergence,
                    },
                },
                Some(Err(blocker)) => PullStatus::Skipped {
                    reason: blocker.reason().to_owned(),
                    divergence,
                },
            }
        }
    };

    let moved = head_before.is_some() && git.head_commit(&worktree).ok() != head_before;
    let setup = (moved && matches!(status, PullStatus::Refreshed | PullStatus::Resolved))
        .then(|| rerun_setup(git, layout, repo, &worktree))
        .flatten();
    (status, setup)
}

/// Re-run `repo`'s setup script after a pull moved its default branch. `None`
/// when the repo has no script; a failure comes back as a `Failed` entry so
/// the refresh it follows is still reported.
fn rerun_setup(git: &impl Git, layout: &Layout, repo: &Repo, worktree: &Utf8Path) -> Option<Entry> {
    let surface = format!("repo {}", repo.name());
    match run_setup_script(git, layout, repo, worktree, &surface, true) {
        Ok(entry) => entry,
        Err(failure) => {
            Some(Entry::new(surface, "setup script", Change::Failed).detail(failure.what))
        }
    }
}

/// A default worktree on a detached `HEAD` would let the fast-forward move
/// only `HEAD`, leaving `refs/heads/<default>` stale. Re-attach it to the
/// default branch when that loses nothing (clean, no operation under way,
/// `HEAD` an ancestor of `FETCH_HEAD`); otherwise report it as skipped.
fn reattach_detached(git: &impl Git, worktree: &Utf8Path, repo: &Repo) -> Result<(), PullStatus> {
    let state = git
        .repo_state(worktree)
        .map_err(|error| PullStatus::Skipped {
            reason: format!("cannot read the default worktree state: {error}"),
            divergence: None,
        })?;
    if state.branch.is_some() || !state.is_repository {
        return Ok(());
    }
    let skip = |detail: &str| PullStatus::Skipped {
        reason: format!("the default worktree is on a detached HEAD; {detail}"),
        divergence: None,
    };
    if state.operation.is_some() {
        return Err(skip("finish the operation in progress first"));
    }
    if git.worktree_dirty(worktree).unwrap_or(true) {
        return Err(skip("it has uncommitted changes"));
    }
    if !git
        .is_ancestor(worktree, "HEAD", "FETCH_HEAD")
        .unwrap_or(false)
    {
        return Err(skip("its HEAD is not behind the fetched tip"));
    }
    git.switch_branch(worktree, repo.default_branch().as_str())
        .map_err(|error| {
            skip(&format!(
                "cannot re-attach it to the default branch: {error}"
            ))
        })
}

/// The part of a worktree refresh both refreshers share: check `worktree` is
/// a repository (`missing` names the caller's own reason when it is not),
/// lift its read-only guard, and fetch `branch` into it.
///
/// Returns the lifted guard on success: the caller holds it across its
/// fast-forward, and dropping it re-applies the guard on every path.
fn lift_and_fetch(
    git: &impl Git,
    worktree: &Utf8Path,
    branch: &BranchName,
    missing: impl FnOnce() -> String,
) -> Result<fs::LiftedGuard, PullStatus> {
    match git.target_state(worktree) {
        Ok(TargetState::Repository) => {}
        Ok(_) => return Err(PullStatus::Failed { reason: missing() }),
        Err(error) => {
            return Err(PullStatus::Failed {
                reason: error.to_string(),
            });
        }
    }
    // Lift the read-only guard (if any) for the git mutation that follows.
    // Returned as a value: the re-guard happens on drop, so no path out of
    // the caller can leave the worktree writable.
    let guard = fs::LiftedGuard::lift(&[worktree]).map_err(|failure| PullStatus::Failed {
        reason: failure.what,
    })?;
    git.fetch_branch(worktree, branch.as_str())
        .map_err(|error| PullStatus::Failed {
            reason: error.to_string(),
        })?;
    Ok(guard)
}

/// Fetch-and-fast-forward the worktree at `worktree`, checked out on
/// `branch` — the refresh of a read-only base worktree a feature session
/// views (`session::base_view::prepare`).
///
/// Same lift/fetch/fast-forward as [`refresh_default`], without its
/// `--diagnose`/`--resolve` handling: a base branch that cannot
/// fast-forward is reported, never reconciled.
pub(crate) fn refresh_worktree(
    git: &impl Git,
    worktree: &Utf8Path,
    branch: &BranchName,
) -> PullStatus {
    let _guard = match lift_and_fetch(git, worktree, branch, || {
        format!("no worktree at `{worktree}`")
    }) {
        Ok(guard) => guard,
        Err(status) => return status,
    };
    match git.fast_forward(worktree) {
        Ok(()) => PullStatus::Refreshed,
        Err(error) => PullStatus::Skipped {
            reason: format!("cannot fast-forward `{branch}`: {error}"),
            divergence: None,
        },
    }
}

/// Fetch-and-fast-forward every registered repo — the **Smart Fetch** sweep
/// `session start` runs before a session's view dir exists and `execute
/// tick` runs once per tick before its fan-out.
///
/// Returns a status per repo, in manifest order, instead of warnings: the
/// warning codes differ per caller (`session.smart_fetch_*` vs
/// `execute.tick_smart_fetch_*`), so turning a [`PullStatus`] into a
/// [`Warning`] is the caller's job, not this function's — passing warning
/// codes in here would make `pull` know about verbs it does not own.
pub(crate) fn refresh_all(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    progress: &dyn Progress,
) -> Vec<(RepoName, PullStatus)> {
    let mut results = Vec::new();
    let total = manifest.repos().len();
    for (index, repo) in manifest.repos().iter().enumerate() {
        progress.step(&fetch_step(index, total, repo));
        let (status, _setup) = refresh_default(git, layout, repo, false, false);
        results.push((repo.name().clone(), status));
    }
    progress.clear();
    results
}
