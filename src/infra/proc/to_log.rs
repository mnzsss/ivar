//! The runners that write a child's output to a log file, with a deadline
//! and a watcher, and the process-group stop behind them.

use std::process::Stdio;

use super::{Command, Error, capture, spawn_error};

/// Run `command` to completion with stdout and stderr written to `log`
/// (truncated first) and stdin at `/dev/null`. Returns the exit code
/// (`None` for a signal death).
///
/// For a long child that must outlive whatever reads this process's output:
/// with inherited streams, a caller piping `ivar` into `head` closes the pipe
/// and the child dies of `SIGPIPE` halfway through its work.
///
/// # Errors
///
/// Returns [`Error::Spawn`] if `log` cannot be created, or `command`
/// cannot be spawned or waited on.
pub fn to_log(command: &Command, log: &camino::Utf8Path) -> Result<Option<i32>, Error> {
    let stdout =
        std::fs::File::create(log.as_std_path()).map_err(|source| spawn_error(command, source))?;
    let stderr = stdout
        .try_clone()
        .map_err(|source| spawn_error(command, source))?;
    let status = command
        .to_std()
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .status()
        .map_err(|source| spawn_error(command, source))?;

    Ok(status.code())
}

/// How a [`to_log_with_deadline`] child ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finished {
    Exited(Option<i32>),
    TimedOut,
    Stopped,
}

/// [`to_log`] with a deadline and a watcher: at each look the log so far is
/// passed to `stop_when`, and `true` kills the child ([`Finished::Stopped`]);
/// reaching `deadline` kills it too ([`Finished::TimedOut`]).
///
/// # Errors
///
/// Returns [`Error::Spawn`] if `log` cannot be created, or `command`
/// cannot be spawned or waited on.
pub fn to_log_with_deadline(
    command: &Command,
    log: &camino::Utf8Path,
    deadline: std::time::Duration,
    stop_when: &dyn Fn(&str) -> bool,
) -> Result<Finished, Error> {
    to_log_with_deadline_and_grace(command, log, deadline, stop_when, GROUP_STOP_GRACE, true)
}

/// Deadline runner which leaves a process group alone when its leader exits normally.
pub(crate) fn to_log_with_deadline_group(
    command: &Command,
    log: &camino::Utf8Path,
    deadline: std::time::Duration,
) -> Result<Finished, Error> {
    to_log_with_deadline_and_grace(command, log, deadline, &|_| false, GROUP_STOP_GRACE, false)
}

const GROUP_STOP_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// [`to_log_with_deadline`] with the time a process group gets between
/// `SIGTERM` and `SIGKILL`.
pub(crate) fn to_log_with_deadline_and_grace(
    command: &Command,
    log: &camino::Utf8Path,
    deadline: std::time::Duration,
    stop_when: &dyn Fn(&str) -> bool,
    grace: std::time::Duration,
    stop_group_on_exit: bool,
) -> Result<Finished, Error> {
    let stdout =
        std::fs::File::create(log.as_std_path()).map_err(|source| spawn_error(command, source))?;
    let stderr = stdout
        .try_clone()
        .map_err(|source| spawn_error(command, source))?;
    let mut child = command
        .to_std()
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        .map_err(|source| spawn_error(command, source))?;
    let started = std::time::Instant::now();
    let group = cfg!(target_os = "linux") && command.process_group;
    let mut pause = POLL_FIRST;
    loop {
        if group {
            if is_zombie(child.id()) {
                if stop_group_on_exit {
                    stop_group(child.id(), grace);
                }
                let status = child
                    .wait()
                    .map_err(|source| spawn_error(command, source))?;
                return Ok(Finished::Exited(status.code()));
            }
        } else if let Some(status) = child
            .try_wait()
            .map_err(|source| spawn_error(command, source))?
        {
            return Ok(Finished::Exited(status.code()));
        }
        let seen = std::fs::read(log.as_std_path()).unwrap_or_default();
        let verdict = if stop_when(&String::from_utf8_lossy(&seen)) {
            Some(Finished::Stopped)
        } else if started.elapsed() >= deadline {
            Some(Finished::TimedOut)
        } else {
            None
        };
        if let Some(verdict) = verdict {
            if group {
                stop_group(child.id(), grace);
            } else {
                let _ = child.kill();
            }
            let _ = child.wait();
            return Ok(verdict);
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(POLL_MAX);
    }
}

/// The first wait between two looks at a running child. Each wait doubles up
/// to [`POLL_MAX`], so a child that ends at once is seen within a few
/// milliseconds and a long one is still looked at ten times a second.
const POLL_FIRST: std::time::Duration = std::time::Duration::from_millis(1);
const POLL_MAX: std::time::Duration = std::time::Duration::from_millis(100);

/// `state` and `pgrp` of `/proc/<pid>/stat`; `None` once the entry is gone.
fn proc_stat(pid: &str) -> Option<(char, String)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, rest) = stat.rsplit_once(')')?;
    let mut fields = rest.split_whitespace();
    let state = fields.next()?.chars().next()?;
    let pgrp = fields.nth(1)?.to_owned();
    Some((state, pgrp))
}

/// Exited but not yet reaped: the pid, and the group it leads, stay reserved.
fn is_zombie(pid: u32) -> bool {
    proc_stat(&pid.to_string()).is_some_and(|(state, _)| state == 'Z')
}

fn group_has_live_member(pgid: u32) -> bool {
    let pgid = pgid.to_string();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .file_name()
            .to_str()
            .and_then(proc_stat)
            .is_some_and(|(state, pgrp)| state != 'Z' && pgrp == pgid)
    })
}

/// TERM, grace, then KILL to the group `leader` leads. The caller reaps the
/// leader only after this returns: until then the kernel cannot hand its pid
/// to a new group, so every signal here reaches the original group.
// ponytail: a full /proc scan at each look, up to every 100 ms of the grace; a pidfd or cgroup when groups get large.
pub(crate) fn stop_group(leader: u32, grace: std::time::Duration) {
    let pgid = format!("-{leader}");
    let _ = capture(&Command::new("kill").args(["-TERM", "--", &pgid]));
    let since = std::time::Instant::now();
    let mut pause = POLL_FIRST;
    while since.elapsed() < grace {
        if !group_has_live_member(leader) {
            return;
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(POLL_MAX);
    }
    let _ = capture(&Command::new("kill").args(["-KILL", "--", &pgid]));
}

/// The last non-blank line of the log [`to_log`] wrote, if any — the line a
/// failing script most likely ended on. Only the log's tail is read, control
/// characters (terminal colour codes) are dropped, and the line is cut to
/// [`LAST_LINE_MAX`] characters, because it is stored and printed as-is.
#[must_use]
pub fn last_log_line(log: &camino::Utf8Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};

    let mut file = std::fs::File::open(log.as_std_path()).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(LOG_TAIL_BYTES)))
        .ok()?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).ok()?;
    String::from_utf8_lossy(&tail)
        .lines()
        .rev()
        .map(|line| line.chars().filter(|c| !c.is_control()).collect::<String>())
        .find(|line| !line.trim().is_empty())
        .map(|line| line.trim().chars().take(LAST_LINE_MAX).collect())
}

/// How much of a log's end [`last_log_line`] reads.
const LOG_TAIL_BYTES: u64 = 4096;

/// The longest line [`last_log_line`] returns, in characters.
const LAST_LINE_MAX: usize = 200;

#[cfg(test)]
#[path = "../../../tests/unit/infra/proc_to_log.rs"]
mod tests;
