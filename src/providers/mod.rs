//! Closed facade dispatching provider-native behaviors by `Provider`.

pub mod capture;
pub mod claude_code;
pub mod codex;
mod home;
pub(crate) mod layers;
pub mod omp;
pub mod opencode;
pub(crate) mod search;
pub mod t3;
pub mod usage;

use crate::domain::guard::{GuardDecision, GuardOutcome, ToolRequest};
use crate::domain::mcp::McpServerDef;
use crate::domain::provider::Provider;
use crate::error::{Failure, FixAction};
use crate::infra::proc::Command;
use camino::Utf8PathBuf;

pub use capture::capture_artifacts;
pub use codex::trust::codex_home as codex_config_home;
pub use codex::trust::guard_trust_at as codex_guard_trust_at;
pub use home::{user_home, user_home_from};

/// Refuse unless the harness that loads project config only from a trusted
/// project (Codex) trusts the hall at `hall_root`.
///
/// # Errors
///
/// A blocked [`crate::error::Failure`] naming the fix.
pub fn require_project_trusted(hall_root: &camino::Utf8Path) -> Result<(), crate::error::Failure> {
    codex::trust::require_project_trusted(hall_root, codex::trust::Then::StartSession)
}

/// Distinguish OMP conversations whose main agents all use the same id.
pub(crate) fn conversation_agent(session: Option<&str>, agent: Option<String>) -> Option<String> {
    match session.filter(|session| !session.is_empty()) {
        Some(session) => Some(format!("{session}-{}", agent.as_deref().unwrap_or("main"))),
        None => agent,
    }
}

/// A managed standalone file artifact owned by a provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedArtifact {
    pub relative_path: Utf8PathBuf,
    pub contents: &'static str,
}

/// What a provider harness can and cannot do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub supports_resume: bool,
    pub supports_review: bool,
    pub interactive: bool,
    pub initial_prompt: bool,
    pub resume_prompt: bool,
}

/// The launch specification for a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaunchContract {
    pub binary: &'static str,
    pub capabilities: Capabilities,
}

/// The plain `<binary> [--continue]` shape most providers start with — only
/// Claude Code's start command carries anything more (its MCP allowlist).
#[must_use]
fn resumable_start_command(binary: &'static str, resume: bool) -> Command {
    let command = Command::new(binary);
    if resume {
        command.arg("--continue")
    } else {
        command
    }
}

/// Returns the launch contract (binary and capabilities) for a provider.
#[must_use]
pub fn launch_contract(provider: Provider) -> LaunchContract {
    match provider {
        Provider::ClaudeCode => claude_code::launch::contract(),
        Provider::OpenCode => opencode::launch::contract(),
        Provider::Omp => omp::launch::contract(),
        Provider::Codex => codex::launch::contract(),
        Provider::T3 => t3::launch::contract(),
    }
}

/// Builds the start command for a provider, validating resume capability.
///
/// `mcp_allowlist` carries the hall-qualified names of the MCP servers the
/// manifest declares. Claude Code serialises them into `--settings` so the
/// user is not prompted to approve servers Ivar itself materialised; an empty
/// list is still passed explicitly, so no project MCP inherits approval.
/// Every other provider ignores it and its argv is unchanged.
///
/// # Errors
///
/// Returns [`Failure`] if `resume` is requested but `provider`'s
/// launch contract does not support it.
pub fn start_command(
    provider: Provider,
    resume: bool,
    mcp_allowlist: &[String],
) -> Result<Command, Failure> {
    let contract = launch_contract(provider);
    if resume && !contract.capabilities.supports_resume {
        return Err(Failure::blocked(
            "harness.no_resume",
            format!("`{}` cannot resume a session", contract.binary),
        )
        .expected("a harness whose capabilities include resume")
        .actual("this harness's `supports_resume` is false")
        .fix(FixAction::safe(
            "session.start_fresh",
            "Start a fresh session instead of resuming.",
        )));
    }
    match provider {
        Provider::ClaudeCode => Ok(claude_code::launch::start_command(resume, mcp_allowlist)),
        Provider::OpenCode => Ok(opencode::launch::start_command(resume)),
        Provider::Omp => Ok(omp::launch::start_command(resume)),
        Provider::Codex => Ok(codex::launch::start_command(resume)),
        Provider::T3 => Err(Failure::blocked(
            "harness.host_launched",
            "`t3` sessions are opened in T3 Code, not launched by ivar",
        )
        .expected("a harness that ivar launches")
        .actual("`t3` is hosted by the T3 Code desktop app")
        .fix(FixAction::safe(
            "session.start_t3",
            "Run `ivar session start --provider t3` or `ivar session connect` to open it in T3 Code.",
        ))),
    }
}

/// Where a base URL or gateway is already configured for `provider`: in its
/// environment, in the user's own config, in a config file under any of
/// `dirs` (the hall root, the session's view dir), or in `user_args`. Request
/// capture would override it, so it refuses instead. `None` when there is none,
/// and for a provider whose requests are not captured.
#[must_use]
pub fn base_url_conflict(
    provider: Provider,
    dirs: &[camino::Utf8PathBuf],
    user_args: &[String],
) -> Option<String> {
    match provider {
        Provider::ClaudeCode => claude_code::launch::base_url_conflict(dirs),
        Provider::Codex => codex::launch::base_url_conflict(dirs, user_args),
        Provider::OpenCode | Provider::Omp | Provider::T3 => None,
    }
}

/// The provider-native argv that hands `prompt` to the agent as its first
/// message. Appended last, after any caller arguments.
///
/// # Errors
///
/// Returns [`Failure`] if `provider` cannot take an initial prompt, or
/// cannot take one when `resume` continues a conversation.
pub fn initial_prompt_args(
    provider: Provider,
    resume: bool,
    prompt: &str,
) -> Result<Vec<String>, Failure> {
    require_initial_prompt(launch_contract(provider), resume)?;
    Ok(match provider {
        Provider::ClaudeCode => claude_code::launch::prompt_args(prompt),
        Provider::OpenCode => opencode::launch::prompt_args(prompt),
        Provider::Omp => omp::launch::prompt_args(prompt),
        Provider::Codex => codex::launch::prompt_args(prompt),
        Provider::T3 => Vec::new(),
    })
}

pub(crate) fn require_initial_prompt(
    contract: LaunchContract,
    resume: bool,
) -> Result<(), Failure> {
    if !contract.capabilities.initial_prompt {
        return Err(Failure::blocked(
            "harness.no_initial_prompt",
            format!("`{}` cannot take an initial prompt", contract.binary),
        )
        .expected("a harness whose capabilities include an initial prompt")
        .actual("this harness's `initial_prompt` is false")
        .fix(FixAction::safe(
            "session.start_without_prompt",
            "Start the session without `--prompt` and send the first message from inside the agent.",
        )));
    }
    if resume && !contract.capabilities.resume_prompt {
        return Err(Failure::blocked(
            "harness.no_resume_prompt",
            format!(
                "`{}` ignores an initial prompt when it resumes a conversation",
                contract.binary
            ),
        )
        .expected("a harness that sends the prompt into the resumed conversation")
        .actual("this harness's `resume_prompt` is false")
        .fix(FixAction::safe(
            "session.start_without_resume_or_prompt",
            "Start a fresh session with `--prompt`, or resume without `--prompt` and send the message from inside the agent.",
        )));
    }
    Ok(())
}

/// The root key under which MCP servers are configured in the provider config file.
#[must_use]
pub fn mcp_root_key(provider: Provider) -> &'static str {
    match provider {
        Provider::ClaudeCode | Provider::T3 => claude_code::mcp::ROOT_KEY,
        Provider::OpenCode => opencode::mcp::ROOT_KEY,
        Provider::Omp => omp::mcp::ROOT_KEY,
        Provider::Codex => codex::mcp::ROOT_KEY,
    }
}

/// A hall-root MCP file the provider also reads, from which sync removes this
/// hall's servers.
#[must_use]
pub fn legacy_mcp_config(provider: Provider) -> Option<&'static str> {
    match provider {
        Provider::Omp => Some(omp::mcp::LEGACY_ROOT_CONFIG),
        Provider::ClaudeCode | Provider::OpenCode | Provider::Codex | Provider::T3 => None,
    }
}

/// Renders the stdio entry a server gets (its [`McpServerDef::proxy_entry`])
/// into provider-native JSON shape.
///
/// [`McpServerDef::proxy_entry`]: crate::domain::mcp::McpServerDef::proxy_entry
#[must_use]
pub fn mcp_server_doc(provider: Provider, server: &McpServerDef) -> serde_json::Value {
    match provider {
        Provider::ClaudeCode | Provider::T3 => claude_code::mcp::server_doc(server),
        Provider::OpenCode => opencode::mcp::server_doc(server),
        Provider::Omp => omp::mcp::server_doc(server),
        Provider::Codex => codex::mcp::server_doc(server),
    }
}

/// Returns the managed standalone file artifacts for a provider.
#[must_use]
pub fn managed_artifacts(provider: Provider) -> Vec<ManagedArtifact> {
    match provider {
        Provider::ClaudeCode | Provider::T3 => claude_code::hook::managed_artifacts(),
        Provider::OpenCode => opencode::hook::managed_artifacts(),
        Provider::Omp => omp::managed_artifacts(),
        Provider::Codex => codex::hook::managed_artifacts(),
    }
}

/// One hall directory projected into a session's provider config dir.
///
/// `hall_source` is hall-relative; `config_relative_dest` is relative to
/// the session's `<view_dir>/<config_dir>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionProjection {
    pub hall_source: Utf8PathBuf,
    pub config_relative_dest: Utf8PathBuf,
}

/// Every provider with commands ([`Provider::has_commands`]) projects its
/// command catalog; the source path is `Provider::commands_dir()`, not a
/// per-provider copy of it. Providers add their own extra projections on top.
#[must_use]
pub fn session_projections(provider: Provider) -> Vec<SessionProjection> {
    let mut projections = Vec::new();
    if provider.has_commands() {
        projections.push(SessionProjection {
            hall_source: Utf8PathBuf::from(provider.commands_dir()),
            config_relative_dest: Utf8PathBuf::from("commands"),
        });
    }
    match provider {
        Provider::ClaudeCode | Provider::OpenCode | Provider::T3 | Provider::Codex => {}
        Provider::Omp => projections.extend(omp::session::extra_projections()),
    }
    projections
}

/// Extracts the search text from a Grep/Glob/Bash tool call, for the
/// guard's skip/follow-up heuristics. `None` for every other tool, and
/// for a Bash command that isn't a search.
pub(crate) fn extract_search_pattern(tool: &str, input: &serde_json::Value) -> Option<String> {
    let raw = match tool.to_ascii_lowercase().as_str() {
        "grep" | "glob" => input.get("pattern")?.as_str()?.to_owned(),
        "bash" => search::bash_search_command(input.get("command")?.as_str()?)?,
        _ => return None,
    };
    Some(crate::domain::graph::truncate_for_storage(&raw))
}

/// Parses provider-specific stdin JSON into a normalized `ToolRequest` and optional cwd.
/// # Errors
///
/// Returns [`Failure`] if `stdin_json` is not valid for `provider`'s
/// tool-request shape.
pub fn parse_tool_request(
    provider: Provider,
    stdin_json: &str,
) -> Result<(ToolRequest, Option<Utf8PathBuf>), Failure> {
    match provider {
        Provider::ClaudeCode | Provider::T3 => claude_code::guard::parse_tool_request(stdin_json),
        Provider::OpenCode => opencode::guard::parse_tool_request(stdin_json),
        Provider::Omp => omp::guard::parse_tool_request(stdin_json),
        Provider::Codex => codex::guard::parse_tool_request(stdin_json),
    }
}

/// Renders a `GuardDecision` into the provider-specific outcome shape and
/// exit code. `context` (repository instructions) rides only on an allow.
#[must_use]
pub fn render_decision(
    provider: Provider,
    decision: &GuardDecision,
    context: Option<&str>,
) -> GuardOutcome {
    match provider {
        Provider::ClaudeCode | Provider::T3 => {
            claude_code::guard::render_decision(decision, context)
        }
        Provider::OpenCode => opencode::guard::render_decision(decision, context),
        Provider::Omp => omp::guard::render_decision(decision, context),
        Provider::Codex => codex::guard::render_decision(decision, context),
    }
}

/// Renders context with no decision, for Claude Code's extra slice hook
/// entries. Always exits 0.
#[must_use]
pub fn render_context(provider: Provider, context: Option<&str>) -> GuardOutcome {
    match provider {
        Provider::ClaudeCode | Provider::T3 => claude_code::guard::render_context(context),
        Provider::Codex => codex::guard::render_context(context),
        Provider::OpenCode | Provider::Omp => GuardOutcome {
            body: context.unwrap_or_default().to_owned(),
            exit_zero: true,
        },
    }
}

#[cfg(test)]
#[path = "../../tests/unit/providers/mod.rs"]
mod tests;

#[cfg(test)]
#[path = "../../tests/unit/providers/mcp.rs"]
mod mcp_tests;

#[cfg(test)]
#[path = "../../tests/unit/providers/hook.rs"]
mod hook_tests;

#[cfg(test)]
#[path = "../../tests/unit/providers/extension.rs"]
mod extension_tests;

#[cfg(test)]
#[path = "../../tests/unit/providers/opencode_plugin.rs"]
mod opencode_plugin_tests;
