//! The commands a session is launched with: the sandbox wrapper ivar spawns,
//! and the line a detached session prints for the human to run.

use camino::Utf8PathBuf;

use crate::domain::name::{FeatureName, SessionId};
use crate::domain::provider::Provider;
use crate::error::Failure;
use crate::infra::proc::Command;
use crate::providers;

/// The `t3` program named in a hint for the human to run.
pub(in crate::action::session) fn t3_program() -> String {
    providers::t3::host::program()
}

/// What a detached session prints for the human to run.
pub(super) fn detached_command(
    provider: Provider,
    session_id: &SessionId,
    view_dir: &camino::Utf8Path,
    hall_root: &camino::Utf8Path,
    feature: Option<&FeatureName>,
    resume: bool,
    prompt: Option<&str>,
) -> String {
    match provider {
        Provider::T3 => {
            let spec = super::super::t3_thread::thread_spec(session_id, feature, view_dir);
            super::super::t3_thread::detached_hint(&t3_program(), hall_root, &spec)
        }
        Provider::ClaudeCode | Provider::OpenCode | Provider::Omp | Provider::Codex => {
            launch_command(
                session_id,
                resume,
                prompt,
                providers::launch_contract(provider).binary,
            )
        }
    }
}

/// The wrapper that re-executes this binary as the hidden
/// `ivar session sandbox` launcher (ADR-0006 D1).
///
/// It names the session, whether to resume, and the provider's binary —
/// nothing more. The provider's own arguments, the session environment and
/// the MCP secrets are built by the launcher from the session record, so
/// that the detached launch and this one are the same launch.
pub(crate) fn wrap_with_sandbox(
    provider: Provider,
    session_id: &SessionId,
    resume: bool,
    prompt: Option<&str>,
) -> Result<Command, Failure> {
    let exe_path = std::env::current_exe().map_err(|e| {
        Failure::failed(
            "session.current_exe_failed",
            format!("failed to determine current ivar binary path: {e}"),
        )
    })?;
    let exe_utf8 = Utf8PathBuf::try_from(exe_path).map_err(|e| {
        Failure::failed(
            "session.invalid_exe_path",
            format!("non-UTF8 binary path: {e}"),
        )
    })?;

    let mut wrapped = Command::new(exe_utf8.as_str());
    wrapped = wrapped.arg("session");
    wrapped = wrapped.arg("sandbox");
    wrapped = wrapped.arg("--session");
    wrapped = wrapped.arg(session_id.as_str());
    if resume {
        wrapped = wrapped.arg("--resume");
    }
    if let Some(prompt) = prompt {
        wrapped = wrapped.arg(format!("--prompt={prompt}"));
    }
    wrapped = wrapped.arg("--");
    wrapped = wrapped.arg(crate::providers::launch_contract(provider).binary);

    Ok(wrapped)
}

/// The detached launch, as a line a human pastes into a shell.
fn launch_command(
    session_id: &SessionId,
    resume: bool,
    prompt: Option<&str>,
    binary: &str,
) -> String {
    let mut command = format!("ivar session sandbox --session {session_id}");
    if resume {
        command.push_str(" --resume");
    }
    if let Some(prompt) = prompt {
        command.push_str(" --prompt=");
        command.push_str(&shell_quote(prompt));
    }
    command.push_str(" -- ");
    command.push_str(binary);
    command
}

/// POSIX single-quoting: every byte is literal inside `'…'`, and a `'` is
/// closed, escaped and reopened.
pub(crate) fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}
