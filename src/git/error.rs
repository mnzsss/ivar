//! Everything that can go wrong talking to git, and how each becomes a
//! user-facing [`Failure`].
//!
//! [`Error`] is this module's own error type; its `Failure` conversion is the
//! single place a git problem acquires a code, an expected/actual pair, and a
//! fix action. The `Git` trait and its [`System`](super::System)
//! implementation stay in `mod.rs` — this file owns only the errors.

use camino::{Utf8Path, Utf8PathBuf};

use crate::error::{Failure, FixAction};
use crate::infra::git_url::hide_credentials;
use crate::infra::{fs, proc};

use super::protect::shell_single_quoted;

/// Everything that can go wrong talking to git.
///
/// The two shapes are deliberate and mean different things to a caller.
/// [`Self::Refused`] is git answering — it ran, understood the request, and
/// declined, and its own stderr is the best sentence anyone has about why.
/// The rest are git never getting that far.
#[derive(Debug, thiserror::Error)]

pub enum Error {
    /// The `git` binary could not be started at all.
    #[error(transparent)]
    Spawn(#[from] proc::Error),

    /// The filesystem would not answer a question this module had to ask it.
    #[error(transparent)]
    Fs(#[from] fs::Error),

    /// git ran and exited non-zero. `detail` is its own stderr.
    ///
    /// Built by [`Self::refused`], or by [`Self::refused_without_command`]
    /// when no invocation stands behind it.
    #[error("{}", refusal(command, operation, detail, folder.as_deref(), *replayable))]
    Refused {
        /// The invocation as a shell line, `git -C '<folder>' ...`. Only worth
        /// showing to a person when `replayable`.
        command: String,
        /// What was asked, without folder or arguments, such as `git commit`.
        operation: String,
        /// git's own diagnostic — the sentence a user can search for.
        detail: String,
        /// The folder of the repository git refused in.
        folder: Option<Utf8PathBuf>,
        /// Whether a person can run `command` by hand and get the same
        /// invocation: `ivar` fed it no input and no index of its own, and no
        /// credential had to be hidden from its arguments.
        replayable: bool,
        /// The executable hook the refused `commit` or `merge` runs.
        hook: Option<String>,
        /// The folder that holds `hook`.
        hooks_dir: Option<Box<Utf8Path>>,
    },

    /// A path was expected to be a git repository and was not, or could not be
    /// opened as one.
    #[error("`{path}` is not a git repository ({detail})")]
    NotARepository {
        path: Utf8PathBuf,
        /// libgit2's own description.
        detail: String,
    },

    /// The repository's `HEAD` is not a symbolic ref to a branch — it is
    /// detached, or points somewhere this tool has no name for.
    #[error("`{path}` has no branch checked out (HEAD is detached)")]
    DetachedHead { path: Utf8PathBuf },

    /// libgit2 handed back a path that is not valid UTF-8.
    #[error("git reported a path that is not valid UTF-8: {display}")]
    NotUtf8 {
        /// Lossy rendering, for the human message only.
        display: String,
    },
}

impl Error {
    /// git's refusal of `command`. `detail` is often git's own words, which may
    /// repeat the credential of an address, so it is hidden here.
    pub(crate) fn refused(command: &proc::Command, detail: impl AsRef<str>) -> Self {
        Self::Refused {
            command: shell_line(command),
            operation: operation_of(command),
            detail: hide_credentials(detail.as_ref()),
            folder: command
                .working_dir()
                .map(Utf8Path::to_path_buf)
                .or_else(|| git_dir_of(command)),
            replayable: command.stdin_text().is_none()
                && command
                    .envs()
                    .iter()
                    .all(|(key, _)| key != "GIT_INDEX_FILE")
                && command
                    .arguments()
                    .iter()
                    .all(|argument| hide_credentials(argument) == *argument),
            hook: None,
            hooks_dir: None,
        }
    }

    /// This refusal, for a command run in something `ivar` removes before a
    /// person could run it again: neither its line nor its folder is shown.
    pub(crate) fn without_replay(mut self) -> Self {
        if let Self::Refused {
            command,
            operation,
            folder,
            replayable,
            ..
        } = &mut self
        {
            command.clone_from(operation);
            *folder = None;
            *replayable = false;
        }
        self
    }

    /// A refusal with no invocation behind it, such as one of libgit2. `what`
    /// names what was asked; it is never offered as a line to run.
    pub(crate) fn refused_without_command(
        folder: Option<&Utf8Path>,
        what: impl Into<String>,
        detail: impl AsRef<str>,
    ) -> Self {
        let what = what.into();
        Self::Refused {
            command: what.clone(),
            operation: what,
            detail: hide_credentials(detail.as_ref()),
            folder: folder.map(Utf8Path::to_path_buf),
            replayable: false,
            hook: None,
            hooks_dir: None,
        }
    }
}

/// The sentence of a refusal. A line that cannot be run by hand is left out.
fn refusal(
    command: &str,
    operation: &str,
    detail: &str,
    folder: Option<&Utf8Path>,
    replayable: bool,
) -> String {
    match folder {
        Some(folder) if !replayable => format!("{operation} refused in `{folder}`: {detail}"),
        _ => format!("`{command}` failed: {detail}"),
    }
}

/// The program and subcommand of `command`, past git's global options.
fn operation_of(command: &proc::Command) -> String {
    match command.arguments().get(subcommand_at(command)) {
        Some(subcommand) => format!("{} {subcommand}", command.program()),
        None => command.program().to_owned(),
    }
}

/// Where the subcommand of `command` is among its arguments.
pub(super) fn subcommand_at(command: &proc::Command) -> usize {
    let arguments = command.arguments();
    let mut at = 0;
    while let Some(argument) = arguments.get(at).filter(|a| a.starts_with('-')) {
        let takes_a_value = matches!(argument.as_str(), "-c" | "-C" | "--git-dir" | "--work-tree");
        at += if takes_a_value { 2 } else { 1 };
    }
    at
}

/// `command` as a line a POSIX shell runs from any folder.
///
/// Not [`proc::Command::display`], which quotes nothing on purpose and serves
/// programs that have no `-C`.
fn shell_line(command: &proc::Command) -> String {
    let mut line = command.program().to_owned();
    if let Some(folder) = command.working_dir() {
        line.push_str(" -C ");
        line.push_str(&shell_single_quoted(folder.as_str()));
    }
    for argument in command.arguments() {
        line.push(' ');
        // Hidden before quoting too: a quote inside a credential is escaped,
        // which would keep the address from being recognised.
        line.push_str(&quoted_if_needed(&hide_credentials(argument)));
    }
    hide_credentials(&line)
}

/// `argument` as it is when a shell reads it literally, single-quoted otherwise.
fn quoted_if_needed(argument: &str) -> String {
    let literal = !argument.is_empty()
        && argument
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:,+@%".contains(c));
    if literal {
        argument.to_owned()
    } else {
        shell_single_quoted(argument)
    }
}

/// The repository named by `--git-dir`, for a command that sets no folder.
fn git_dir_of(command: &proc::Command) -> Option<Utf8PathBuf> {
    let mut arguments = command.arguments().iter();
    arguments.find(|argument| *argument == "--git-dir")?;
    arguments.next().map(Utf8PathBuf::from)
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        // The `#[error(...)]` attribute is the single source of the sentence.
        let what = error.to_string();

        match error {
            // Both already carry their own code and fix action.
            Error::Spawn(source) => source.into(),
            Error::Fs(source) => source.into(),

            // Blocked, unlike the general refusal below: git looks for an
            // identity before it writes anything, so the commit it declined to
            // record does not exist and nothing was left half-done.
            Error::Refused { detail, .. } if lacks_an_identity(&detail) => Failure::blocked(
                "git.identity_missing",
                "git has no author identity configured, so it cannot record a commit",
            )
            .expected("`user.name` and `user.email` to be set, globally or for this repository")
            .actual(detail)
            .fix(
                FixAction::safe(
                    "git.set_identity",
                    "Tell git who you are — `ivar` deliberately does not supply a name of its \
                     own, because a commit landing in your repository must carry your authorship.",
                )
                .command(
                    "git config --global user.name \"Your Name\" && \
                     git config --global user.email \"you@example.com\"",
                ),
            ),

            // Failed, not Blocked: git got as far as trying. A clone that dies
            // halfway leaves a partial directory behind, and telling the caller
            // "nothing happened" would be a lie they would act on.
            Error::Refused {
                command,
                operation: _,
                detail,
                folder,
                replayable,
                hook,
                hooks_dir,
            } => {
                let mut failure = Failure::failed("git.command_failed", what)
                    .expected("git to complete the operation")
                    .actual(detail);
                // First: a hook says why in its own words, if at all, and git
                // does not mark them as the hook's.
                if let Some((hook, dir)) = hook.zip(hooks_dir) {
                    failure = failure.fix(FixAction::safe(
                        "git.satisfy_hook",
                        format!(
                            "The `{hook}` hook in `{dir}` runs before git records the commit, \
                             and may be what refused it. Satisfy the hook, then run the same \
                             `ivar` command again."
                        ),
                    ));
                }
                failure.fix(if replayable {
                    FixAction::safe(
                        "git.read_the_error",
                        "Run this line in a terminal — git's own message names what it needs.",
                    )
                    .command(command)
                } else {
                    let place = folder.map_or_else(String::new, |folder| format!(" in `{folder}`"));
                    FixAction::safe(
                        "git.read_the_error",
                        format!(
                            "git's own message names what it needs. Fix that{place}, then run \
                             the same `ivar` command again."
                        ),
                    )
                })
            }

            Error::NotARepository { path, detail } => {
                Failure::blocked("git.not_a_repository", what)
                    .expected(format!("`{path}` to be a git repository"))
                    .actual(detail)
                    .fix(
                        FixAction::safe(
                            "git.resync_hall",
                            "Run `ivar sync` to rebuild what is missing under `.ivar/`.",
                        )
                        .command("ivar sync"),
                    )
            }

            Error::DetachedHead { path } => Failure::blocked("git.detached_head", what)
                .expected("HEAD to name a branch")
                .actual(format!("`{path}` has a detached HEAD"))
                .fix(FixAction::unsafe_(
                    "git.checkout_a_branch",
                    "Check out a branch in that worktree — ivar cannot pick one for you.",
                )),

            Error::NotUtf8 { display } => Failure::blocked("git.path_not_utf8", what)
                .expected("a path that is valid UTF-8")
                .actual(display)
                .fix(FixAction::unsafe_(
                    "git.rename_to_utf8",
                    "Rename the offending path to valid UTF-8.",
                )),
        }
    }
}

/// Whether git refused because it has no identity to attribute a commit to.
///
/// Matched on the two config keys rather than on the English prose around
/// them: `user.name` and `user.email` are literal config keys that no
/// translation rewrites, whereas "Author identity unknown" is a translatable
/// sentence. Both keys must appear, so a refusal that merely mentions one —
/// `git config --get user.email` on a machine that has none — stays the
/// generic command failure.
///
/// Best effort by construction. Anything this does not recognise keeps
/// today's behaviour, which is git's own message and a fix action pointing at
/// it; nothing is hidden by guessing wrong.
fn lacks_an_identity(detail: &str) -> bool {
    detail.contains("user.name") && detail.contains("user.email")
}
