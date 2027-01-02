//! Which runs may print the update notice. The decision itself is
//! `domain::upgrade::notice_enabled`; this reads the process state it needs.

use crate::cli::context::ContextCommand;
use crate::cli::root::{Command, McpCommand, SessionCommand};
use crate::cli::{GraphCommand, MemoryCommand};
use crate::domain::upgrade::NoticeContext;
use crate::infra::term;

/// Verbs a program runs and reads back: provider hooks (`guard`,
/// `session env`), the MCP stdio server, git's credential protocol and the
/// relay contract. Their output carries no colour, whatever the flag or env
/// says (N-STDERR-HOOKS).
pub(super) fn is_hook_verb(command: &Command) -> bool {
    matches!(
        command,
        Command::Guard(_)
            | Command::GitCredential(_)
            | Command::Session(SessionCommand::Env(_) | SessionCommand::Relay(_))
            | Command::Graph(GraphCommand::Mcp(_))
            | Command::Mcp(McpCommand::Proxy(_))
    )
}

/// Verbs that skip the update notice. Context inspection only connects to
/// the hall MCP servers explicitly requested by `--live-mcp`.
fn is_machine_verb(command: &Command) -> bool {
    is_hook_verb(command)
        || matches!(
            command,
            Command::Upgrade(_)
                | Command::UpgradeNotice(_)
                | Command::Profile(_)
                | Command::Memory(MemoryCommand::FetchPreferences)
                | Command::Context(
                    ContextCommand::Inspect(_)
                        | ContextCommand::Suggest { .. }
                        | ContextCommand::Usage(_)
                )
        )
}

pub(super) fn notice_context(json: bool, command: &Command) -> NoticeContext {
    NoticeContext {
        opted_out: std::env::var_os("IVAR_NO_UPDATE_CHECK").is_some_and(|v| !v.is_empty()),
        ci: std::env::var_os("CI").is_some(),
        stderr_tty: term::is_tty(term::Stream::Stderr),
        machine_output: json,
        machine_verb: is_machine_verb(command),
        release_build: crate::action::upgrade::notice::release_build(),
    }
}

pub(crate) fn chat_enabled() -> bool {
    crate::action::upgrade::notice::chat_enabled()
}

#[cfg(test)]
#[path = "../../tests/unit/app/notice.rs"]
mod tests;
