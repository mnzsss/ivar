//! The subprocess boundary. Nothing else in this crate touches
//! `std::process`.
//!
//! `ivar` shells out for exactly three reasons, and they want different
//! things from this module:
//!
//! - **git mutations and anything touching a remote** (ADR-0001 §3). Short,
//!   quiet, and their output is *evidence* — a failing `git clone`'s stderr is
//!   the sentence that ends up inside a [`Failure`](crate::error::Failure). So
//!   they [`capture`].
//! - **a repo's setup script**. Long (a `pnpm install` is minutes), noisy, and
//!   the user wants to watch it. Capturing would leave them staring at a frozen
//!   line, which is the failure the predecessor's own setup runner was written
//!   to avoid — it inherits the terminal on purpose. So they [`inherit`].
//! - **a program that is meant to outlive `ivar`** — the editor
//!   `ivar feature workspace` opens. There is nothing to capture and nobody
//!   to watch: the command's own output is already written by the time the
//!   window appears, and waiting would hold the terminal open for as long as
//!   the editor is. So they [`detach`], which spawns, drops the child on the
//!   floor, and returns.
//!
//! The first two block the calling thread for as long as they're asked to
//! wait; [`detach`] never blocks at all.
//! There is no async runtime in this crate, and adding one is an
//! architectural change, not a dependency bump.
//!
//! # A non-zero exit is data, not an error
//!
//! [`Error`] has one variant and it means *the program never ran*: not found,
//! not executable, working directory gone. Everything a program says by
//! finishing comes back in [`Output`] for the caller to interpret, because
//! "non-zero" means something different in every program `ivar` runs — `git
//! worktree list` exits 128 for a path that is not a repository, which is a
//! perfectly good answer to a question, and `git merge --ff-only` exits 1 for
//! "would not fast-forward", which is the thing being tested.
//!
//! Folding that into `Err` would push every caller into digging an exit code
//! back out of an error type it only wrapped a moment earlier.
//!
//! # Output is decoded lossily
//!
//! `stdout` and `stderr` come back as `String` via
//! [`String::from_utf8_lossy`], never as a UTF-8 error. A subprocess that
//! writes a stray byte is not a case any user can act on, and the only thing
//! this crate does with captured output is put it in a message. Failing there
//! would replace a readable error with an unreadable one.

use std::io;
use std::io::Write;
use std::process::Stdio;

#[cfg(target_os = "linux")]
use std::os::unix::process::CommandExt;

use crate::error::{Failure, FixAction};
use crate::infra::git_url::hide_credentials;

mod alive;
mod command;
mod cwd;
mod to_log;

pub use alive::{is_alive, start_time};
pub use command::Command;
#[cfg(test)]
pub(crate) use command::{Redirect, redirect_on_this_thread};
pub use cwd::is_program_running_in;
pub(crate) use to_log::stop_group;
pub(crate) use to_log::to_log_with_deadline_group;
pub use to_log::{Finished, last_log_line, to_log, to_log_with_deadline};

/// What a program said by finishing.
///
/// See the module doc comment: a non-zero [`Self::code`] is an answer, not an
/// error.
#[derive(Debug, Clone)]
pub struct Output {
    /// The exit code, or `None` when the process was killed by a signal.
    pub code: Option<i32>,
    /// Captured standard output, trailing whitespace trimmed, decoded lossily.
    pub stdout: String,
    /// Captured standard error, trailing whitespace trimmed, decoded lossily.
    pub stderr: String,
}

impl From<std::process::Output> for Output {
    fn from(output: std::process::Output) -> Self {
        Self {
            code: output.status.code(),
            stdout: decode(&output.stdout),
            stderr: decode(&output.stderr),
        }
    }
}

impl Output {
    /// Whether the program exited zero. A signal death is not success.
    #[must_use]
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }

    /// The most useful sentence this program produced, for an error message:
    /// its stderr, or its stdout when stderr is empty (plenty of programs
    /// report on the wrong stream), or a description of the exit itself when
    /// both are. An address in it loses its credential.
    #[must_use]
    pub fn diagnostic(&self) -> String {
        if !self.stderr.is_empty() {
            return hide_credentials(&self.stderr);
        }
        if !self.stdout.is_empty() {
            return hide_credentials(&self.stdout);
        }
        match self.code {
            Some(code) => format!("exited {code} with no output"),
            None => "killed by a signal".to_owned(),
        }
    }
}

/// Run `command` to completion, capturing both streams.
///
/// Stdin defaults to `/dev/null`: a git invocation must never block on a
/// credential prompt nobody can see. When [`Command::stdin`] was set the text
/// is fed to the child instead, then the pipe is closed — the case that runner
/// exists for is feeding a captured diff to `git patch-id`, which is local
/// processing and so has no prompt to block on. The caller owns the meaning of
/// the exit code — see the module doc comment.
///
/// # Errors
///
/// Returns [`Error::Spawn`] if `command` cannot be spawned or waited
/// on.
pub fn capture(command: &Command) -> Result<Output, Error> {
    capture_raw(command).map(Output::from)
}

/// Capture both streams without decoding or trimming their bytes.
pub(crate) fn capture_raw(command: &Command) -> Result<std::process::Output, Error> {
    let mut std_command = command.to_std();
    match command.stdin_text() {
        Some(text) => {
            std_command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let mut child = std_command
                .spawn()
                .map_err(|source| spawn_error(command, source))?;
            let stdin = child.stdin.take();
            // Fed while the output is drained: a child that answers as it reads
            // would otherwise fill its pipe and stop reading.
            std::thread::scope(|scope| {
                scope.spawn(move || {
                    if let Some(mut stdin) = stdin {
                        let _ = stdin.write_all(text.as_bytes());
                        // `stdin` drops here, closing the pipe and signalling EOF.
                    }
                });
                child.wait_with_output()
            })
            .map_err(|source| spawn_error(command, source))
        }
        None => std_command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|source| spawn_error(command, source)),
    }
}

/// [`capture`] with a deadline: a child still running after `timeout` is
/// killed and `Ok(None)` comes back. For programs that may block on a prompt
/// nobody can answer, such as a Keychain access dialog.
///
/// # Errors
///
/// Returns [`Error::Spawn`] if `command` cannot be spawned or waited on.
pub fn capture_with_timeout(
    command: &Command,
    timeout: std::time::Duration,
) -> Result<Option<Output>, Error> {
    use std::io::Read;

    let mut child = command
        .to_std()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|source| spawn_error(command, source))?;
    let drain = |stream: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut stream) = stream {
                let _ = stream.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out = drain(child.stdout.take().map(|s| Box::new(s) as _));
    let err = drain(child.stderr.take().map(|s| Box::new(s) as _));

    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(20)),
            Err(source) => return Err(spawn_error(command, source)),
        }
    };
    let stdout = out.join().unwrap_or_default();
    let stderr = err.join().unwrap_or_default();
    Ok(status.map(|status| Output {
        code: status.code(),
        stdout: decode(&stdout),
        stderr: decode(&stderr),
    }))
}

/// Run `command` to completion with all three streams inherited, so the user
/// watches it happen. Returns the exit code (`None` for a signal death).
///
/// Stdin is inherited too, which is the deliberate difference from
/// [`capture`]: a setup script that needs an SSH passphrase or a `sudo`
/// password has to be able to ask.
///
/// # Errors
///
/// Returns [`Error::Spawn`] if `command` cannot be spawned or waited
/// on.
pub fn inherit(command: &Command) -> Result<Option<i32>, Error> {
    let status = command
        .to_std()
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|source| spawn_error(command, source))?;

    Ok(status.code())
}

/// Spawn `command` and return the moment it is running, without waiting for
/// it and without giving it any stream.
///
/// The other three runners all wait, which is wrong for a program whose whole
/// job is to outlive this process: an editor launched from `ivar feature
/// workspace` keeps running long after the command has printed its outcome,
/// and waiting would hold the terminal for as long as the editor is open.
///
/// All three streams are `/dev/null`. Inheriting them would let a launcher's
/// chatter land in the middle of a rendered outcome; piping them would give
/// the child a buffer nobody drains, which is a deadlock the moment it fills.
///
/// The child is never reaped, so it is a zombie until this process exits a
/// few milliseconds later and `init` adopts it. Double-forking to avoid that
/// would cost an `unsafe` block and a second process, for a child that
/// outlives its parent by design.
///
/// # Errors
///
/// Returns [`Error::Spawn`] if `command` cannot be spawned.
pub fn detach(command: &Command) -> Result<(), Error> {
    command
        .to_std()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|source| spawn_error(command, source))?;

    Ok(())
}

/// Spawn `command` and return at once, with stdout and stderr appended to `log`
/// and stdin at `/dev/null`.
///
/// [`detach`] for a child whose output is worth keeping: a hook that cannot
/// wait for a hall sync still wants to know, later, why it did not push. The
/// child leads its own process group, so the end of the caller's session does
/// not signal it. Like [`detach`], the child is never reaped.
///
/// # Errors
///
/// Returns [`Error::Spawn`] if `log` cannot be opened, or `command` cannot be
/// spawned.
pub fn detach_to_log(command: &Command, log: &camino::Utf8Path) -> Result<(), Error> {
    let stdout = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log.as_std_path())
        .map_err(|source| spawn_error(command, source))?;
    let stderr = stdout
        .try_clone()
        .map_err(|source| spawn_error(command, source))?;
    command
        .clone()
        .process_group()
        .to_std()
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        .map_err(|source| spawn_error(command, source))?;

    Ok(())
}

/// Replace this process with `command`.
///
/// The launcher case (ADR-0006 D1): a child that has applied a Landlock
/// ruleset to itself hands the restricted process to the provider, and
/// `CommandExt::exec` does that in safe Rust — the ruleset survives
/// `execve` and no `pre_exec` is needed.
///
/// On Linux a successful call never returns, so `Err` is the only way back:
/// `exec` returns an `io::Error` exactly when the program never ran. On
/// other platforms the command is spawned, waited on, and its exit
/// code returned — the code the calling process would have carried anyway.
///
/// A failed call leaves `SIGPIPE` at its default disposition (std resets it
/// before `execve`), so the caller should exit soon after an `Err`.
///
/// # Errors
///
/// Returns [`Error::Spawn`] if `command` cannot be replaced/spawned
/// (Linux), or if it cannot be spawned or waited on (elsewhere).
pub fn exec(command: &Command) -> Result<Option<i32>, Error> {
    #[cfg(target_os = "linux")]
    {
        let source = command.to_std().exec();
        Err(spawn_error(command, source))
    }

    #[cfg(not(target_os = "linux"))]
    {
        let status = command
            .to_std()
            .status()
            .map_err(|source| spawn_error(command, source))?;
        Ok(status.code())
    }
}

/// The shell an interactive view spawns: the user's `SHELL`, or `bash`.
#[must_use]
pub fn user_shell() -> String {
    resolve_shell(std::env::var("SHELL").ok().as_deref())
}

/// Pure half of [`user_shell`], so the fallback is testable without
/// touching the process environment.
#[must_use]
fn resolve_shell(shell: Option<&str>) -> String {
    match shell {
        Some(shell) if !shell.is_empty() => shell.to_owned(),
        _ => "bash".to_owned(),
    }
}

fn spawn_error(command: &Command, source: io::Error) -> Error {
    Error::Spawn {
        command: command.display(),
        program: command.program().to_owned(),
        source,
    }
}

/// Lossy, then trailing whitespace trimmed — every consumer of a captured
/// stream wants the sentence, not the newline the program ended it with.
fn decode(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw).trim_end().to_owned()
}

/// The one thing that can go wrong that is not the program's own answer: it
/// never ran.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The program could not be started: not on `PATH`, not executable, or its
    /// working directory does not exist.
    #[error("could not run `{command}`: {source}")]
    Spawn {
        /// The full invocation, as [`Command::display`] renders it.
        command: String,
        /// The program alone, for the fix action.
        program: String,
        #[source]
        source: io::Error,
    },
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        // The `#[error(...)]` attribute is the single source of the sentence.
        let what = error.to_string();

        match error {
            Error::Spawn {
                program, source, ..
            } => Failure::blocked("proc.spawn_failed", what)
                .expected(format!("`{program}` to be installed and on PATH"))
                .actual(source.to_string())
                .fix(FixAction::safe(
                    "proc.install_program",
                    format!("Install `{program}`, or put it on PATH, then try again."),
                )),
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/infra/proc.rs"]
mod tests;
