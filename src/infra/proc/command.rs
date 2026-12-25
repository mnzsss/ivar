//! [`Command`], the value every runner in `proc` spawns, and the test-only
//! seam that swaps a program for its fake.

use std::ffi::OsStr;
use std::process::Command as StdCommand;

use camino::Utf8PathBuf;

use crate::infra::git_url::hide_credentials;

/// A program to run: what, with which arguments, from where, with which
/// environment overrides.
///
/// Built with the chaining setters, then handed to [`capture`](super::capture) or [`inherit`](super::inherit).
/// Holding the invocation as a value (rather than driving
/// `std::process::Command` in place) is what lets both runners share one
/// [`Command::display`] — the string that ends up in an error message has to be
/// the command the user can read back, and deriving it separately at each call
/// site is how it stops matching what actually ran.
#[derive(Debug, Clone)]
pub struct Command {
    program: String,
    args: Vec<String>,
    cwd: Option<Utf8PathBuf>,
    env: Vec<(String, String)>,
    stdin: Option<String>,
    clear_env: bool,
    pub(super) process_group: bool,
    uninterrupted: bool,
}

impl Command {
    /// What git exports for the programs its hooks run, so that their git
    /// commands find the repository of the hook. See [`Self::to_std`]; a caller
    /// that spawns through its own mechanism drops these itself.
    pub(crate) const HOOK_REPOSITORY: [&'static str; 7] = [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_PREFIX",
    ];

    /// A command that runs `program`, inheriting the parent environment.
    #[must_use]
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            stdin: None,
            clear_env: false,
            process_group: false,
            uninterrupted: false,
        }
    }

    /// Append one argument.
    #[must_use]
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Append several arguments, in order.
    #[must_use]
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    /// Run from `dir` instead of the parent's working directory.
    ///
    /// Every caller in this crate sets this. Inheriting the process's working
    /// directory would reintroduce exactly the ambient dependency
    /// [`crate::action::Ctx`] exists to remove.
    #[must_use]
    pub fn cwd(mut self, dir: impl Into<Utf8PathBuf>) -> Self {
        self.cwd = Some(dir.into());
        self
    }

    /// Set one environment variable, on top of the inherited environment.
    ///
    /// Setting a variable to the empty string is meaningful and is *not* the
    /// same as unsetting it — `GIT_ASKPASS=` is how git is told to stop looking
    /// for an askpass helper, and it is why this module offers no `env_remove`.
    #[must_use]
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Start the child from an empty environment; only the variables set
    /// with [`Self::env`] reach it.
    #[must_use]
    pub fn env_clear(mut self) -> Self {
        self.clear_env = true;
        self
    }

    /// Make the child lead its own process group, so a stop reaches every
    /// process it started.
    #[must_use]
    pub fn process_group(mut self) -> Self {
        self.process_group = true;
        self
    }

    /// Put the child in a process group of its own, so that what stops the
    /// group of this process, such as Ctrl-C on a terminal, lets it finish.
    ///
    /// A terminal stops a group like that when it reads from it, and nothing
    /// would say why this process waits. So on Unix the child, and what it
    /// starts, ignore those stops: the read fails instead. A shell sets that
    /// up, as doing it here takes `unsafe`.
    #[must_use]
    pub fn uninterrupted(mut self) -> Self {
        self.uninterrupted = true;
        self
    }

    /// Feed `text` to the program on standard input, then close it.
    ///
    /// For an argument that is really *input* rather than a flag: a prompt
    /// long enough, or punctuated enough, that argv is the wrong channel for
    /// it. `opencode run` is the case this exists for — it reads stdin to EOF
    /// and uses it as the message, verbatim, where the same text passed as a
    /// positional argument comes back wrapped in the CLI's own quoting.
    ///
    /// Honoured by [`capture`](super::capture);
    /// [`inherit`](super::inherit) keeps stdin on the terminal, deliberately —
    /// it runs no program this crate has input to give, and will not notice
    /// this field being set.
    #[must_use]
    pub fn stdin(mut self, text: impl Into<String>) -> Self {
        self.stdin = Some(text.into());
        self
    }

    /// The invocation as a human reads it back, for error messages.
    ///
    /// Deliberately not shell-quoted: it names the program and its arguments
    /// for someone reading a failure, and quoting would suggest it is safe to
    /// paste into a shell verbatim when an argument contains a space. An
    /// address among them loses its credential.
    #[must_use]
    pub fn display(&self) -> String {
        let mut rendered = self.program.clone();
        for arg in &self.args {
            rendered.push(' ');
            rendered.push_str(arg);
        }
        hide_credentials(&rendered)
    }

    /// The program to run. Exposed so a consumer that spawns through its own
    /// mechanism (e.g. `portable-pty`, which is not a `std::process` runner)
    /// can rebuild the invocation from the same value this module would have
    /// run — the one source of truth for what runs.
    #[must_use]
    pub fn program(&self) -> &str {
        &self.program
    }

    /// The working directory the runners set, if any. Exposed for the same
    /// reason as [`Self::program`]: a caller that builds a launch has to be
    /// able to assert where it runs.
    #[must_use]
    pub fn working_dir(&self) -> Option<&camino::Utf8Path> {
        self.cwd.as_deref()
    }

    /// The arguments, in order.
    #[must_use]
    pub fn arguments(&self) -> &[String] {
        &self.args
    }

    /// The environment overrides.
    #[must_use]
    pub fn envs(&self) -> &[(String, String)] {
        &self.env
    }

    /// The text to feed the program on standard input, if any. Never part of
    /// [`Self::display`]: the whole reason a caller uses it is that the text
    /// is too big, or too punctuated, to read back on one line.
    #[must_use]
    pub fn stdin_text(&self) -> Option<&str> {
        self.stdin.as_deref()
    }

    /// Everything both runners configure identically.
    ///
    /// Setting the working directory also rewrites `PWD`, because
    /// [`StdCommand::current_dir`] does not: the child would otherwise inherit
    /// this process's `PWD` and read back a directory it is not in. A shell
    /// keeps the two in step on every `cd`; a spawned process has to be told.
    /// Programs that trust `$PWD` over `getcwd` are not exotic — an OpenCode
    /// executor spawned in a Feature Session View Dir with `PWD` still naming
    /// the hall rooted its whole session at the hall: the hall's config, the
    /// hall's plugins, and every path its tools resolved. Applied before the
    /// explicit overrides, so a caller that really means to set `PWD` itself
    /// still wins.
    ///
    /// [`Self::HOOK_REPOSITORY`] is dropped for the same reason. When a git hook
    /// runs ivar, those variables name the repository of the hook, and git
    /// follows them before it looks at the directory it runs in: `ivar hall
    /// sync` in a hook of another repository committed the hall's files there.
    pub(super) fn to_std(&self) -> StdCommand {
        let redirect = redirected(&self.program);
        let target = redirect.as_ref().unwrap_or(self);
        let mut command = if cfg!(unix) && self.uninterrupted {
            let mut shell = StdCommand::new("sh");
            shell.args([
                "-c",
                r#"trap '' TTIN TTOU; exec "$0" "$@""#,
                &target.program,
            ]);
            shell
        } else {
            StdCommand::new(&target.program)
        };
        if let Some(redirect) = &redirect {
            command.args(redirect.args.iter().map(OsStr::new));
        }
        command.args(self.args.iter().map(OsStr::new));
        for name in Self::HOOK_REPOSITORY {
            command.env_remove(name);
        }
        if let Some(dir) = &self.cwd {
            command.current_dir(dir);
            command.env("PWD", dir);
        }
        if self.clear_env {
            command.env_clear();
            if let Some(dir) = &self.cwd {
                command.env("PWD", dir);
            }
        }
        #[cfg(target_os = "linux")]
        if self.process_group {
            std::os::unix::process::CommandExt::process_group(&mut command, 0);
        }
        #[cfg(unix)]
        if self.uninterrupted {
            std::os::unix::process::CommandExt::process_group(&mut command, 0);
        }
        // A child a unit test spawns stays inside the test's temp dir: neither
        // git nor a nested `ivar` may reach a hall the run happens to sit in.
        // A cleared env stays cleared: its caller chose every variable.
        #[cfg(test)]
        if !self.clear_env {
            command.envs(crate::test_support::temp_ceilings());
        }
        for (key, value) in redirect.iter().flat_map(|r| &r.env).chain(&self.env) {
            command.env(key, value);
        }
        command
    }
}

/// The program a test registered in place of `program` on this thread.
#[cfg(not(test))]
fn redirected(_program: &str) -> Option<Command> {
    None
}

#[cfg(test)]
fn redirected(program: &str) -> Option<Command> {
    REDIRECT.with(|slot| slot.borrow().get(program).cloned())
}

#[cfg(test)]
thread_local! {
    static REDIRECT: std::cell::RefCell<std::collections::HashMap<String, Command>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Run `to` wherever this thread would spawn `program`, until the guard
/// drops. Thread-scoped because tests run in parallel threads that share one
/// process environment, and `unsafe_code` is forbidden, so `PATH` cannot be
/// changed instead. Test-only: an external program is swapped for its fake
/// and nothing internal is replaced. A second redirect for the same program
/// replaces the first, and dropping either clears it.
#[cfg(test)]
pub(crate) fn redirect_on_this_thread(program: &str, to: Command) -> Redirect {
    REDIRECT.with(|slot| slot.borrow_mut().insert(program.to_owned(), to));
    Redirect(program.to_owned())
}

/// Clears this thread's redirect for its program when dropped.
#[cfg(test)]
#[derive(Debug)]
pub(crate) struct Redirect(String);

#[cfg(test)]
impl Drop for Redirect {
    fn drop(&mut self) {
        REDIRECT.with(|slot| slot.borrow_mut().remove(&self.0));
    }
}
