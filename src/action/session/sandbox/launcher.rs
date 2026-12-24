//! The internal launcher: the process that puts a session's provider under the
//! write sandbox.

use super::{Sandbox, SandboxStatus};
use crate::action::session::guard::WritableSet;
use crate::action::session::request_capture;
use crate::domain::feature::Feature;
use crate::error::Failure;
use crate::store::layout::Layout;

/// Decide whether this launch captures requests, and prepare it: the refusals
/// (unsupported provider, existing gateway, no port) all come before anything
/// is launched.
#[allow(clippy::print_stderr)]
fn prepare_request_capture(
    layout: &Layout,
    state: &crate::domain::session::SessionState,
    session: &crate::domain::session::SessionRef,
    user_args: &[String],
) -> Result<Option<request_capture::Launch>, Failure> {
    let (requested, tampered) = request_capture::recorded_request(&session.view_dir);
    let decision = request_capture::resolve(layout, state.provider, requested)?;
    // The TUI's `start` already reported the warnings before it drew its
    // frame; the launcher runs inside the agent's terminal and stays quiet.
    if std::env::var_os(request_capture::ANNOUNCED_ENV).is_none() {
        for warning in tampered.iter().chain(&decision.warnings) {
            eprintln!("[ivar] warning: {}: {}", warning.subject, warning.what);
        }
    }
    let Some(upstream) = decision.upstream else {
        return Ok(None);
    };
    request_capture::ensure_no_gateway(layout, state.provider, Some(&session.view_dir), user_args)?;
    request_capture::Launch::prepare(layout, &session.id, upstream).map(Some)
}

/// Run the internal launcher: resolve the session from disk, rebuild its
/// provider launch, apply the sandbox, and exec the provider.
///
/// The launch is built before the ruleset is applied: building it reads the
/// manifest and the secret store, and there is no reason to do either under
/// a write restriction.
#[allow(clippy::print_stderr)]
pub fn run_launcher(
    ctx: &crate::action::Ctx,
    session_id_str: &str,
    resume: bool,
    prompt: Option<&str>,
    argv: &[String],
) -> Result<(), Failure> {
    let Some((program, user_args)) = argv.split_first() else {
        return Err(Failure::blocked(
            "sandbox.launcher_missing_command",
            "no command specified to run inside sandbox",
        ));
    };

    let layout = crate::action::discover_hall(ctx)?;
    let manifest = crate::action::read_manifest(&layout)?;

    let session_ref = crate::action::session::lookup::resolve(&layout, Some(session_id_str), None)?;
    let state = session_ref.state.as_ref().ok_or_else(|| {
        Failure::blocked(
            "session.state_missing",
            format!("session `{session_id_str}` has no state.json record"),
        )
    })?;
    crate::action::session::launch::ensure_provider_binary(state.provider, program)?;
    let launch = prepare_request_capture(&layout, state, &session_ref, user_args)?;

    let feature = match &session_ref.feature {
        Some(feat_name) => Feature::read(&layout, feat_name)?,
        None => None,
    };

    let capture_url = launch.as_ref().map(request_capture::Launch::base_url);
    let command = crate::action::session::launch::provider_command(
        &layout,
        &manifest,
        state.provider,
        &session_ref.view_dir,
        &session_ref.id,
        session_ref.feature.as_ref(),
        resume,
        prompt,
        user_args,
        capture_url.as_deref(),
    )?;

    let set = match &feature {
        Some(feat) => WritableSet::from_session(&layout, feat, &session_ref.view_dir)?,
        None => WritableSet::from_discovery(&layout, &session_ref.view_dir)?,
    };

    let mut sandbox = Sandbox::from_writable_set(
        &set,
        &layout,
        feature.as_ref(),
        state.provider,
        &session_ref.id,
    )?;
    // The proxy writes captures from this process, which Landlock restricts.
    if let Some(launch) = &launch {
        sandbox = sandbox.with_write_root(launch.dir());
    }
    if super::landlock_available() {
        sandbox = add_global_skill_roots(ctx, sandbox);
    }
    let command = command.env("TMPDIR", sandbox.temp_root().as_str());
    let status = sandbox.apply()?;

    match &status {
        SandboxStatus::Enforced => {
            eprintln!("[ivar] write guard: kernel Landlock sandbox active");
        }
        SandboxStatus::Degraded { reason } => {
            eprintln!("[ivar] write guard: degraded ({reason})");
        }
        SandboxStatus::Unavailable { reason } => {
            eprintln!("[ivar] write guard: unavailable ({reason})");
        }
    }

    // Serving starts after the ruleset, so the proxy threads are confined too.
    let proxy = match launch {
        Some(launch) => {
            let dir = launch.dir().to_owned();
            let proxy = launch.serve(&layout, &session_ref.id)?;
            // The TUI already printed the line before it drew its frame.
            if std::env::var_os(request_capture::ANNOUNCED_ENV).is_none() {
                eprintln!("{}", request_capture::notice(&dir));
            }
            Some(proxy)
        }
        None => None,
    };

    // `exec` replaces this process, and the proxy lives in it: with capture on
    // the provider is a child instead, and the proxy stops when it exits.
    let exit = if proxy.is_some() {
        crate::infra::proc::inherit(&command)?
    } else {
        crate::infra::proc::exec(&command)?
    };
    drop(proxy);
    match exit {
        Some(0) | None => Ok(()),
        Some(code) => Err(Failure::failed(
            "sandbox.process_failed",
            format!("`{program}` exited with {code}"),
        )
        .expected("the provider process to exit successfully with 0")
        .actual(format!("exit code {code}"))
        .fix(crate::error::FixAction::safe(
            "session.inspect_provider_output",
            "Inspect the provider output printed above for errors or diagnostics.",
        ))),
    }
}

#[allow(clippy::print_stderr)]
fn add_global_skill_roots(ctx: &crate::action::Ctx, mut sandbox: Sandbox) -> Sandbox {
    match crate::action::global::folders_to_write(ctx) {
        Ok(roots) => {
            for root in roots {
                sandbox = sandbox.with_write_root(&root);
            }
        }
        Err(failure) => eprintln!("[ivar] warning: global skills: {}", failure.what),
    }
    sandbox
}
