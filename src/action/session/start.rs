//! `ivar session start` — the heart of the tool.
//!
//! A session materialises a **view dir** — a directory of symlinks, one per
//! promoted repo, pointing at the feature worktrees, plus a real per-session
//! harness config dir — spawns the hall's agent harness inside it, and opens
//! the TUI (master-detail, embedded PTY).
//!
//! # The model, in one paragraph
//!
//! The view dir is *the* thing an agent session works in: a single directory
//! where `../api` and `../web` are real git worktrees on the same branch.
//! Every repo entry is a symlink (ARCHITECTURE.md: no Windows, symlinks are
//! the point), but the harness's own config dir (`.claude/`, `.opencode/`) is
//! a **real directory**, not a symlink to the hall's — only its `commands/`
//! subdirectory is symlinked back to the hall, so the hall's shipped
//! `/ivar-*` commands reach the agent without a session's config writes
//! landing in the hall. See [`super::view`] for why.
//!
//! # What this slice wires
//!
//! - The view dir (symlinks per promoted repo; a real harness config dir with
//!   `commands/` symlinked in from the hall; the active plan projected in;
//!   `work` linked to the hall's `docs/<feature>/` on a feature session; the
//!   bootstrap instructions — see [`super::view`]).
//! - The base view (see [`super::base_view`]): before the view dir is
//!   materialised, every repo the feature does not promote is prepared at
//!   its base — the root feature's declared base branch, through a
//!   read-only `.ivar/repos/<repo>/<base>` worktree cut or fast-forwarded
//!   here (warnings only), or a parent's feature worktree — rather than
//!   always the default branch.
//! - The harness spawn through [`crate::harness`] with real `portable-pty`.
//! - The TUI loop, driven by the [`crate::tui`] modules.
//!
//! # Discovery sessions
//!
//! Naming no feature starts a **discovery session**: the view dir still holds
//! one symlink per repo, but every repo points at its read-only default-branch
//! worktree and the session record binds nothing. It lives under
//! `.ivar/sessions/<id>/` instead of a feature's tree, and `session convert` is
//! what later binds it to a feature — once, one way.
//!
//! The TUI loop is the one place the crate runs an event loop; everything
//! below it stays the pure/step-driven design from ARCHITECTURE.md, seam 6.

use std::time::SystemTime;

use crate::action::Ctx;
use crate::action::repo::pull;
use crate::domain::feature::Feature;
use crate::domain::name::{FeatureName, SessionId};
use crate::domain::provider::Provider;
use crate::domain::session::{SessionState, rfc3339_now};
use crate::error::{Outcome, Report, Warning};
use crate::git;
use crate::providers;
use crate::store::capture_proxy_state;
use crate::store::captures;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

use super::super::{discover_hall, read_manifest};
use super::{base_view, hook, lookup, request_capture, view};

use command::detached_command;
pub(super) use command::t3_program;
pub(crate) use command::{shell_quote, wrap_with_sandbox};
use gates::{check_relay, launch_preflight, relay_needs_feature, resolve_provider};
pub use outcome::{CaptureOutcome, StartOutcome};
use terminal::run_tui;

mod command;
mod gates;
mod outcome;
mod terminal;

/// What `ivar session start` needs.
#[derive(Debug, Clone)]
pub struct StartInput {
    /// The feature to open a session for. `None` starts a **discovery
    /// session**: no feature bound, every repo read-only on its default
    /// branch.
    pub feature: Option<String>,
    /// Resume an existing session (honoured only for harnesses whose
    /// capabilities include resume).
    pub resume: bool,
    /// The provider to run. `None` uses the hall's default provider.
    pub provider: Option<String>,
    /// Create the session without launching a provider. The View Dir persists
    /// after this command returns, until an explicit `session stop`.
    pub detached: bool,
    /// Relay: a fresh session on the same feature under a different provider
    /// than the feature's most recent session. Requires `--provider`.
    pub relay: bool,
    /// The agent's first message. Never written to `state.json`.
    pub prompt: Option<String>,
    /// The context profile to start under; `None` takes the local, then the
    /// hall, default, then the implicit `all`.
    pub profile: Option<String>,
    /// Capture this session's model requests, whatever `.ivar/local.json`
    /// says. Refused for a provider that cannot capture.
    pub capture: bool,
}

/// The record of a session that is starting.
fn new_state(
    provider: Provider,
    started_at: &str,
    feature: Option<&Feature>,
    profile: &crate::domain::context::profile::Resolved,
    capture_requested: bool,
) -> SessionState {
    let mut state = SessionState::new(provider, started_at);
    if let Some(feature) = feature {
        state.bind(feature.name.clone(), started_at);
    }
    state.profile = profile.recorded_name();
    state.capture_requested = capture_requested;
    state
}

/// Start a session: materialise the view dir, spawn the agent, run the TUI.
///
/// Without a tty (a pipe, a CI run, an agent's own shell) there is no
/// terminal to run the TUI in, so the start behaves as detached: nothing
/// spawns, and the caller is told where the view dir is and how to launch
/// the provider under a write guard instead. That keeps `session start`
/// scriptable without faking a terminal. A **detached** session (whether
/// requested or forced by a missing tty) skips the spawn entirely — the
/// View Dir persists, discoverable by `session connect`, until an explicit
/// stop.
#[expect(
    clippy::too_many_lines,
    reason = "one linear sequence of checks, then the launch"
)]
pub fn start(ctx: &Ctx, input: StartInput) -> Outcome<StartOutcome> {
    let layout = discover_hall(ctx)?;
    let repo_store = crate::action::repo::lock_store(&layout)?;
    let manifest = read_manifest(&layout)?;

    let feature = match input.feature {
        Some(raw) => Some(Feature::read_or_not_found(
            &layout,
            &FeatureName::new(raw)?,
        )?),
        None => None,
    };

    // An unrestricted session cannot coexist with a successful partial
    // integration: it could move a locked promotion. Refused before the smart
    // fetch, the view dir, the hooks, or any spawn.
    if let Some(feature) = &feature {
        crate::action::feature::ensure_unrestricted_session_allowed(&layout, feature)?;
    }

    // Resolved and checked against the hall before anything is created.
    let profile = crate::action::context::profile::resolve(
        ctx,
        &layout,
        &manifest,
        input.profile.as_deref(),
    )?;

    let provider = resolve_provider(&manifest, input.provider.as_deref())?;
    crate::action::context::profile::ensure_filters_supported(&profile, provider)?;
    if input.resume {
        let contract = providers::launch_contract(provider);
        if !contract.capabilities.supports_resume {
            providers::start_command(provider, true, &[])?;
        }
    }
    if let Some(prompt) = input.prompt.as_deref() {
        providers::initial_prompt_args(provider, input.resume, prompt)?;
    }
    if input.relay {
        let feature = feature.as_ref().ok_or_else(relay_needs_feature)?;
        check_relay(&layout, &feature.name, input.provider.as_deref(), provider)?;
    }

    // Refused here for a provider that cannot capture, before any view dir.
    let capture = request_capture::resolve(&layout, provider, input.capture)?;
    // A session with no tty is detached: nothing launches, so nothing captures.
    let detached = input.detached
        || (provider != Provider::T3
            && !crate::infra::term::is_tty(crate::infra::term::Stream::Stdout));
    if capture.upstream.is_some() && !detached {
        // Capture is on or the session does not start: a base URL that is
        // already set, or a port that cannot be bound, refuses it now.
        request_capture::ensure_no_gateway(&layout, provider, None, &[])?;
        drop(request_capture::bind()?);
    }

    let opens_in_host = provider == Provider::T3 && !input.detached;
    if opens_in_host {
        providers::t3::host::preflight()?;
    }
    // A Codex session that would run unguarded is refused here, before the
    // view dir exists.
    let preflight_warning = launch_preflight(&layout, feature.as_ref(), provider, input.detached)?;

    // 1. Smart Fetch, before the view dir exists: refresh every registered
    //    repo's default branch, best-effort per repo (valhalla's Smart Fetch).
    //    The refresh is fetch-and-fast-forward of the read-only default
    //    worktree — never a promoted repo's feature worktree — and a fetch
    //    that lands new files needs a writable target, so this runs before
    //    the guard-applying materialisation below.
    let mut warnings = smart_fetch_warnings(&layout, &manifest, ctx);
    warnings.extend(preflight_warning);
    warnings.extend(capture.warnings);
    warnings.extend(purge_captures(&layout, SystemTime::now()));

    // 1b. The base view, also before the view dir: every repo the feature
    //     does not promote whose root feature declares an explicit base gets
    //     its read-only base worktree cut or fast-forwarded (see
    //     `base_view`), for the same writable-target reason as the Smart
    //     Fetch. Best-effort: every failure is a warning. A discovery
    //     session has no feature and so no base.
    if let Some(feature) = &feature {
        let base_warnings = base_view::prepare(&git::System, &layout, &manifest, feature);
        warnings.extend(base_warnings);
    }

    // 2. The view dir and the session record. A discovery session lives in
    //    the hall's own session tree, and its record stays unbound.
    let session_id = SessionId::new(uuid::Uuid::new_v4().to_string())?;
    let view_dir = match &feature {
        Some(feature) => layout.feature_session(&feature.name, &session_id),
        None => layout.discovery_session(&session_id),
    };
    warnings.extend(
        view::materialise_under(
            &layout,
            &manifest,
            feature.as_ref(),
            provider,
            &view_dir,
            profile.recorded_name().as_deref(),
        )?
        .warnings,
    );
    if capture.upstream.is_some() && !detached {
        // The view dir's own `.claude` / `.codex` config exists only now. A
        // gateway there refuses the session before its record is written.
        if let Err(failure) =
            request_capture::ensure_no_gateway(&layout, provider, Some(&view_dir), &[])
        {
            drop(std::fs::remove_dir_all(view_dir.as_std_path()));
            return Err(failure);
        }
    }
    let started_at = rfc3339_now();
    let state = new_state(
        provider,
        &started_at,
        feature.as_ref(),
        &profile,
        input.capture,
    );
    state.write(&view_dir)?;
    drop(repo_store);

    warnings.extend(crate::action::context::snapshot::on_session_start(
        &view_dir,
        session_id.as_str(),
        provider,
        &profile.hash,
    ));

    // 3. Session hooks, after the view dir and the record exist (a hook reads
    //    `IVAR_SESSION_PATH`) and before the agent spawns (a hook brings up the
    //    database the agent is about to talk to). Failure warns; it never
    //    stops the session — see `session::hook`. A discovery session
    //    promotes nothing, so there is no worktree for a hook to run in.
    if let Some(feature) = &feature {
        warnings.extend(hook::run_session_hooks(
            &layout,
            &manifest,
            feature,
            &view_dir,
            &session_id,
        ));
    }

    // 4. The agent command — skipped entirely for a detached session, and
    //    also when stdout is not a tty (there is no TUI to run it under, and
    //    spawning without one just leaves an agent with no one attached).
    let capture_outcome = capture.upstream.is_some().then(|| CaptureOutcome {
        directory: layout.captures_dir().join(session_id.as_str()),
    });
    let feature_name = feature.as_ref().map(|record| &record.name);
    let mut opened_in_host = false;
    if opens_in_host {
        let (open_warnings, opened) = open_in_t3(&layout, &session_id, feature_name, &view_dir);
        warnings.extend(open_warnings);
        opened_in_host = opened;
    } else if !detached {
        let mut command =
            wrap_with_sandbox(provider, &session_id, input.resume, input.prompt.as_deref())?;
        if let Some(capture) = &capture_outcome {
            // Said once, here, before the frame: nothing about capture is
            // drawn inside the TUI, so the launcher must not say it again.
            announce_capture(&capture.directory);
            command = command.env(request_capture::ANNOUNCED_ENV, "1");
        }
        let width = crate::infra::term::width();
        let height = 24;

        run_tui(command, &view_dir, &layout, width, height)?;
    }

    let launch_command = detached.then(|| {
        detached_command(
            provider,
            &session_id,
            &view_dir,
            layout.root(),
            feature_name,
            input.resume,
            input.prompt.as_deref(),
        )
    });

    let memory_notice = (detached && feature.is_none()).then_some(UNBOUND_MEMORY_NOTICE);

    Ok(Report::with_warnings(
        StartOutcome {
            view_dir,
            feature: feature.map(|feature| feature.name),
            provider,
            session_id: session_id.to_string(),
            detached,
            launch_command,
            opened_in_host,
            memory_notice: memory_notice.map(str::to_owned),
            capture: capture_outcome,
        },
        warnings,
    ))
}

/// The one line a capturing session prints, on stderr, before the TUI frame.
#[allow(clippy::print_stderr)]
fn announce_capture(directory: &camino::Utf8Path) {
    eprintln!("{}", request_capture::notice(directory));
}

/// A detached discovery session is bound to no feature, and an MCP server
/// started before it exists is never told its id, so the memory tools of that
/// server cannot tell which feature a call belongs to. It is a notice, not a
/// warning: nothing went wrong, and a warning would turn the exit code to 1.
const UNBOUND_MEMORY_NOTICE: &str = "The memory MCP tools of a server started before this session are not bound to it: pass `feature` to memory_query, memory_write_page, memory_patch_page, memory_delete_page and memory_review, or confirm the review with `ivar memory review <feature> --confirm`.";

fn purge_captures(layout: &Layout, now: SystemTime) -> Vec<Warning> {
    let warning =
        |subject, what| Warning::new("session.capture_purge_failed", subject, what).advisory();
    let sessions = match captures::CaptureSessions::open(layout) {
        Ok(None) => return Vec::new(),
        Ok(Some(sessions)) => sessions,
        Err(error) => {
            return vec![warning(
                layout.captures_dir().into_string(),
                format!("could not list captures: {error}"),
            )];
        }
    };
    let mut active: std::collections::HashSet<String> = match lookup::list_all(layout) {
        Ok(sessions) => sessions
            .into_iter()
            .map(|session| session.id.to_string())
            .collect(),
        Err(error) => {
            return vec![warning(
                layout.captures_dir().into_string(),
                format!("could not determine active sessions: {}", error.what),
            )];
        }
    };
    // A live hall capture proxy writes to its own directory: keep it.
    if let Ok(Some(state)) = capture_proxy_state::read(layout)
        && state.is_alive()
    {
        active.insert(state.proxy_id);
    }
    captures::purge(sessions, &active, now)
        .errors
        .into_iter()
        .map(|(path, error)| {
            warning(
                path.display().to_string(),
                format!("could not purge captures: {error}"),
            )
        })
        .collect()
}

fn smart_fetch_warnings(layout: &Layout, manifest: &Manifest, ctx: &Ctx) -> Vec<Warning> {
    pull::refresh_all(&git::System, layout, manifest, ctx.progress())
        .into_iter()
        .filter_map(|(repo, status)| match status {
            pull::PullStatus::Refreshed => None,
            // The Smart Fetch sweep never resolves — that is a `repo pull
            // --resolve` action, not a session start.
            pull::PullStatus::Resolved => None,
            pull::PullStatus::Failed { reason } => Some(Warning::new(
                "session.smart_fetch_failed",
                repo.to_string(),
                reason,
            )),
            pull::PullStatus::Skipped { reason, .. } => Some(Warning::new(
                "session.smart_fetch_skipped",
                repo.to_string(),
                reason,
            )),
        })
        .collect()
}

/// Opens the session's thread in the hall's T3 project; a failure is a warning so the session
/// survives. The flag is true only once T3 confirmed the thread.
fn open_in_t3(
    layout: &Layout,
    session_id: &SessionId,
    feature: Option<&FeatureName>,
    view_dir: &camino::Utf8Path,
) -> (Vec<Warning>, bool) {
    let mut warnings = vec![Warning::new(
        "session.no_kernel_sandbox",
        session_id.as_str(),
        "a t3 session has no kernel sandbox: the agent is a child of T3 Code, so the guard hook is the only enforcement and Bash can write outside the session's writable set",
    )];
    let spec = super::t3_thread::thread_spec(session_id, feature, view_dir);
    let opened = match providers::t3::host::open_thread(layout.root(), &spec.title, &spec.message) {
        Ok(()) => true,
        Err(reason) => {
            warnings.push(Warning::new(
                "session.t3_open_failed",
                session_id.as_str(),
                format!(
                    "{reason}; open the session later with `ivar session connect {session_id}`"
                ),
            ));
            false
        }
    };
    (warnings, opened)
}

#[cfg(test)]
#[path = "../../../tests/unit/action/session/start.rs"]
mod tests;
