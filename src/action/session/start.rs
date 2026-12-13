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

use std::io;
use std::time::SystemTime;

use camino::Utf8PathBuf;

use crate::action::Ctx;
use crate::action::repo::pull;
use crate::domain::feature::Feature;
use crate::domain::name::{FeatureName, SessionId};
use crate::domain::provider::Provider;
use crate::domain::session::{SessionState, rfc3339_now};
use crate::error::{Failure, FixAction, Outcome, Report, Warning, WriteHuman};
use crate::git;
use crate::infra::fs;
use crate::infra::proc::Command;
use crate::providers;
use crate::store::captures;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::tui;
use crate::tui::driver::{Driver, ShellSpec};
use crate::tui::pty::PtsPty;

use super::super::{discover_hall, read_manifest};
use super::{base_view, hook, lookup, request_capture, view};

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

/// Where a session's model requests are captured.
#[derive(Debug, Clone, serde::Serialize)]
pub struct CaptureOutcome {
    /// The directory the requests are written to.
    pub directory: Utf8PathBuf,
}

/// What `ivar session start` did — a summary, since the interactive part
/// ends when the user quits the TUI.
#[derive(Debug, Clone, serde::Serialize)]
pub struct StartOutcome {
    /// The session's view dir.
    pub view_dir: Utf8PathBuf,
    /// The feature this session is bound to. `None` for a discovery session.
    pub feature: Option<FeatureName>,
    /// The provider that ran.
    pub provider: Provider,
    /// The session id (a UUID, from the view dir's name).
    pub session_id: String,
    /// Whether the session was created detached (no provider launched).
    pub detached: bool,
    /// Command to launch provider under enforcement (set when detached).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_command: Option<String>,
    /// Whether `session start` opened the view dir in a host application (T3 Code).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub opened_in_host: bool,
    /// What a detached discovery session cannot do for memory (set when
    /// detached and bound to no feature).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_notice: Option<String>,
    /// Set when request capture is on for this session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture: Option<CaptureOutcome>,
}

impl WriteHuman for StartOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        let subject = match &self.feature {
            Some(feature) => format!("Session `{}` for feature `{feature}`", self.session_id),
            None => format!("Discovery session `{}`", self.session_id),
        };
        if self.opened_in_host {
            return writeln!(
                w,
                "{subject} opened in T3 Code. View dir: {}",
                self.view_dir
            );
        }
        if self.detached {
            writeln!(
                w,
                "{subject} started detached (no provider launched). View dir: {}",
                self.view_dir
            )?;
            if let Some(cmd) = &self.launch_command {
                writeln!(w, "To launch provider under write guard:\n  {cmd}")?;
            }
            if let Some(notice) = &self.memory_notice {
                writeln!(w, "Note: {notice}")?;
            }
            if let Some(capture) = &self.capture {
                writeln!(
                    w,
                    "Request capture is on: the launch writes model requests to {}",
                    capture.directory
                )?;
            }
            Ok(())
        } else {
            writeln!(w, "{subject} ended. View dir: {}", self.view_dir)
        }
    }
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

/// What a detached session prints for the human to run.
fn detached_command(
    provider: Provider,
    session_id: &SessionId,
    view_dir: &camino::Utf8Path,
    resume: bool,
    prompt: Option<&str>,
) -> String {
    match provider {
        Provider::T3 => format!("{} app {view_dir}", providers::t3::host::program()),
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
    if opens_in_host {
        warnings.extend(open_in_t3(&session_id, &view_dir));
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
            opened_in_host: opens_in_host,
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

/// Refuse a Codex session that would start without ivar's guard, or an
/// OpenCode one that would load a config layer outside it. The refusal is only
/// a warning for a detached session, asked for or forced by a stdout that is
/// not a tty: its launch command goes through the same check
/// (`session::launch::provider_command`) when it is run.
fn launch_preflight(
    layout: &Layout,
    feature: Option<&Feature>,
    provider: Provider,
    detached: bool,
) -> Result<Option<Warning>, Failure> {
    if !matches!(provider, Provider::Codex | Provider::OpenCode) {
        return Ok(None);
    }
    let detached = detached || !crate::infra::term::is_tty(crate::infra::term::Stream::Stdout);
    // The view dir does not exist yet; every layer above it does.
    let sessions_dir = match feature {
        Some(feature) => layout.feature_sessions_dir(&feature.name),
        None => layout.discovery_sessions_dir(),
    };
    let checked = if provider == Provider::Codex {
        providers::codex::trust::preflight(layout.root(), &sessions_dir)
    } else {
        providers::opencode::layers::preflight(layout.root(), &sessions_dir)
    };
    match checked {
        Ok(()) => Ok(None),
        Err(failure) if detached => Ok(Some(Warning::new(
            failure.code,
            layout.root().as_str(),
            format!(
                "{}; launching this session will be refused until this is fixed",
                failure.what
            ),
        ))),
        Err(failure) => Err(failure),
    }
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
    let active = match lookup::list_all(layout) {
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

/// Opens the view dir in T3 Code; a failed open is a warning so the session survives.
fn open_in_t3(session_id: &SessionId, view_dir: &camino::Utf8Path) -> Vec<Warning> {
    let mut warnings = vec![Warning::new(
        "session.no_kernel_sandbox",
        session_id.as_str(),
        "a t3 session has no kernel sandbox: the agent is a child of T3 Code, so the guard hook is the only enforcement and Bash can write outside the session's writable set",
    )];
    if let Err(reason) = providers::t3::host::open(view_dir) {
        warnings.push(Warning::new(
            "session.t3_open_failed",
            session_id.as_str(),
            format!("{reason}; open the session later with `ivar session connect {session_id}`"),
        ));
    }
    warnings
}

/// A relay hands one feature's work to a different provider. With no feature
/// named there is no work to hand over.
fn relay_needs_feature() -> Failure {
    Failure::blocked(
        "session.relay_needs_feature",
        "a relay must name the feature to relay on",
    )
    .expected("a feature argument on a relay")
    .actual("no feature given, which would be a discovery session")
    .fix(FixAction::safe(
        "session.relay_pass_feature",
        "Pass the feature to relay on, or drop `--relay` to start a discovery session.",
    ))
}

/// Resolve the provider to run: `raw` parsed, or the manifest's default.
fn resolve_provider(manifest: &Manifest, raw: Option<&str>) -> Result<Provider, Failure> {
    match raw {
        Some(value) => value.parse::<Provider>().map_err(Failure::from),
        None => Ok(manifest.providers().default_provider()),
    }
}

/// The relay gates, checked before any state is touched. A relay must name
/// the provider to switch to, there must be a previous session on the feature
/// to relay from, and the provider must actually differ — a same-provider
/// restart is a plain session, not a relay (valhalla: "a Relay passes the
/// work, never the thread").
fn check_relay(
    layout: &Layout,
    feature_name: &FeatureName,
    raw_provider: Option<&str>,
    provider: Provider,
) -> Result<(), Failure> {
    if raw_provider.is_none() {
        return Err(Failure::blocked(
            "session.relay_needs_provider",
            "a relay must name the provider to switch to",
        )
        .expected("an explicit `--provider` on a relay")
        .actual("no `--provider` given")
        .fix(FixAction::safe(
            "session.relay_pass_provider",
            "Pass `--provider` with the provider you want the relay to run under.",
        )));
    }

    let previous = lookup::most_recent(layout, feature_name)?.ok_or_else(|| {
        Failure::blocked(
            "session.relay_no_previous",
            format!("feature `{feature_name}` has no previous session to relay from"),
        )
        .expected("an earlier session on this feature")
        .actual("no live session with a session record on this feature")
        .fix(FixAction::safe(
            "session.start_plain",
            "Start a plain session instead — a relay continues the work of an ended one.",
        ))
    })?;

    let previous_provider = previous.state.as_ref().map(SessionState::provider);
    if previous_provider == Some(provider) {
        return Err(Failure::blocked(
            "session.relay_same_provider",
            format!(
                "relay must switch provider; the most recent session on `{feature_name}` already ran `{provider}`"
            ),
        )
        .expected("a provider different from the previous session's")
        .actual(format!("the previous session ran `{provider}`"))
        .fix(FixAction::safe(
            "session.relay_other_provider",
            "Pass `--provider` with a different provider, or drop `--relay` for a plain fresh session.",
        )));
    }

    Ok(())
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
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// Run the TUI over the agent's PTY: pump its output, render one frame, and
/// hand control back.
///
/// This slice wires the *structure*: the agent spawns in the view dir, its
/// output flows through the driver's `screen` seam, and the widget renders
/// the hall snapshot. The full interactive loop (raw mode, event reading,
/// pumping, quit cleanup) lives in `tui::master_detail` and is what
/// `ivar feature view` runs; here the TUI renders once and returns, which is
/// what keeps the agent's session scriptable without a live loop.
fn run_tui(
    command: crate::infra::proc::Command,
    view_dir: &camino::Utf8Path,
    layout: &Layout,
    width: u16,
    height: u16,
) -> Result<(), Failure> {
    // One shell — the agent — running in the view dir. The driver spawns the
    // initially focused shell eagerly, so the agent starts here.
    let shells = vec![ShellSpec {
        cwd: view_dir.to_path_buf(),
        command,
        unavailable: None,
    }];
    // Sized to the panel, not to the terminal: the agent draws inside the
    // right-hand box, so that is the width its lines have to wrap at.
    let area = ratatui::layout::Rect::new(0, 0, width, height);
    let (panel_width, panel_height) = tui::widget::panel_size(area);
    let mut driver = Driver::new(shells, PtsPty::new, panel_width, panel_height);

    // Drain whatever the agent produced at startup, then render one frame.
    let _ = driver.pump();
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height))
        .map_err(|source| {
            Failure::failed(
                "session.terminal_failed",
                format!("could not open a terminal: {source}"),
            )
            .fix(FixAction::safe(
                "session.retry",
                "Try again in a real terminal.",
            ))
        })?;

    let feature_names = collect_features(layout);
    let rows = feature_rows(layout, &feature_names);
    let prefix = tui::master_detail::Prefix::from_env();
    let snapshot = driver.snapshot(layout.root().as_str(), &rows, prefix.label());
    let _ = terminal.draw(|frame| tui::widget::render(&snapshot, frame.area(), frame.buffer_mut()));

    Ok(())
}

/// The features in the hall, sorted, for the TUI's left list.
fn collect_features(layout: &Layout) -> Vec<FeatureName> {
    let mut names = Vec::new();
    let dir = layout.features_dir();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries {
            if let Some(name) = entry.file_name()
                && let Ok(name) = FeatureName::new(name)
            {
                names.push(name);
            }
        }
    }
    names.sort();
    names
}

/// The ready-made [`tui::widget::Row`]s for the TUI's left list: one per
/// feature, with a one-word status. Reading the hall is the action's job —
/// the TUI must not touch the store (ARCHITECTURE.md's layering table).
fn feature_rows(layout: &Layout, names: &[FeatureName]) -> Vec<tui::widget::Row> {
    names
        .iter()
        .map(|name| {
            let status = Feature::read(layout, name)
                .ok()
                .flatten()
                .map(|feature| {
                    if feature.promotions.is_empty() {
                        "empty".to_owned()
                    } else {
                        format!(
                            "{}/{}",
                            feature.count_worktrees(crate::domain::feature::WorktreeState::Ready),
                            feature.promotions.len()
                        )
                    }
                })
                .unwrap_or_else(|| "unreadable".to_owned());
            tui::widget::Row {
                label: name.to_string(),
                status,
            }
        })
        .collect()
}

/// The real PTY for a session is `tui::pty::PtsPty` — `portable-pty`
/// behind the [`Pty`] seam, shared with `ivar feature view`.
#[cfg(test)]
#[path = "../../../tests/unit/action/session/start.rs"]
mod tests;
