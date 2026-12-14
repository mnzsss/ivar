//! The session's provider launch, as one value.
//!
//! `ivar` launches a provider from two places: the TUI on an interactive
//! `session start`, and the hidden `ivar session sandbox` launcher a
//! detached session is started through (ADR-0006 D1). Both must produce the
//! same invocation — provider-native arguments, the session environment,
//! MCP secrets, and the view dir as the working directory — so it is built
//! here, once, from the session's record on disk.
//!
//! Not to be confused with `crate::providers::*::launch`, which owns one
//! provider's argv. This module composes that with the session's own facts.

use camino::Utf8Path;

use crate::action::session::env::SessionEnv;
use crate::action::session::request_capture;
use crate::domain::name::{FeatureName, SessionId};
use crate::domain::provider::Provider;
use crate::error::{Failure, FixAction};
use crate::infra::proc::Command;
use crate::providers;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

/// The provider invocation for one session.
///
/// `user_args` are appended after the generated arguments: a caller that
/// repeats a flag means to override, and every provider CLI here takes the
/// last occurrence.
///
/// `capture_url` is the proxy's base URL when this launch captures requests,
/// and `None` otherwise: the command is then exactly what it was without
/// capture.
#[allow(clippy::too_many_arguments)]
pub(crate) fn provider_command(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    view_dir: &Utf8Path,
    session_id: &SessionId,
    feature: Option<&FeatureName>,
    resume: bool,
    prompt: Option<&str>,
    user_args: &[String],
    capture_url: Option<&str>,
) -> Result<Command, Failure> {
    // Codex starts without the guard, silently, unless it trusts the hall and
    // the guard hook: refuse that launch rather than run unguarded.
    if provider == Provider::Codex {
        providers::codex::trust::preflight(layout.root(), view_dir)?;
    }
    // OpenCode loads config from every dir up to the hall root, outside the
    // guard: refuse a layer a shell write planted there.
    if provider == Provider::OpenCode {
        providers::opencode::layers::preflight(layout.root(), view_dir)?;
    }
    compose(
        layout,
        manifest,
        provider,
        view_dir,
        session_id,
        feature,
        resume,
        prompt,
        user_args,
        capture_url,
    )
}

/// [`provider_command`] after the preflights: argv, environment, secrets.
#[allow(clippy::too_many_arguments)]
fn compose(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    view_dir: &Utf8Path,
    session_id: &SessionId,
    feature: Option<&FeatureName>,
    resume: bool,
    prompt: Option<&str>,
    user_args: &[String],
    capture_url: Option<&str>,
) -> Result<Command, Failure> {
    let allowlist = crate::domain::mcp::hall_mcp_allowlist(manifest.name(), manifest.mcp_servers());
    let mut command = providers::start_command(provider, resume, &allowlist)?;
    // Before the user's arguments, which win, and before the prompt, which
    // follows `--`.
    if let (Some(url), Provider::Codex) = (capture_url, provider) {
        command = command.args(request_capture::codex_args(url));
    }
    command = command.args(user_args.iter().cloned());
    if let Some(prompt) = prompt {
        command = command.args(providers::initial_prompt_args(provider, resume, prompt)?);
    }
    let mut command =
        SessionEnv::build(layout, session_id, view_dir, provider, feature).apply(command);
    if let Some(url) = capture_url {
        command = request_capture::apply_env(command, provider, url);
    }
    let command =
        crate::action::mcp::inject_session_mcp_secrets(command, layout, manifest, provider);

    Ok(command.cwd(view_dir.to_path_buf()))
}

/// Refuse a program that is not this session's provider.
///
/// The launcher rebuilds the invocation from the session's provider, so an
/// argv naming anything else has no meaning: there is no contract to
/// rebuild for `ls`.
pub(crate) fn ensure_provider_binary(provider: Provider, program: &str) -> Result<(), Failure> {
    let expected = providers::launch_contract(provider).binary;
    if program == expected {
        return Ok(());
    }
    Err(Failure::blocked(
        "sandbox.launcher_foreign_program",
        format!("`{program}` is not the provider this session runs"),
    )
    .expected(format!("`{expected}`, the session provider's binary"))
    .actual(format!("`{program}`"))
    .fix(FixAction::safe(
        "session.launch_session_provider",
        format!(
            "Run `{expected}` through the launcher, or start a session on the provider you want."
        ),
    )))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/session/launch.rs"]
mod tests;
