//! `ivar session connect` — re-bind to an existing live session.
//!
//! Valhalla's **Connect**: locate a live session by id-prefix and/or feature,
//! refresh the feature's base view (see [`super::base_view`]), re-materialise
//! its View Dir to match the feature's current promotion state
//! (idempotent — a no-op when nothing drifted, but it repairs symlinks and
//! read-only guards left stale), and emit the session binding
//! (`IVAR_SESSION_ID`, `IVAR_FEATURE`, `IVAR_SESSION_PATH`). Used to resume
//! after the agent restarted or a new conversation began.

use std::io;

use camino::Utf8PathBuf;
use serde::Serialize;

use crate::action::feature::promote::{self, PromoteInput};
use crate::domain::context::profile::Resolved;
use crate::domain::feature::{Feature, GateState};
use crate::domain::name::{FeatureName, RepoName};
use crate::domain::provider::Provider;
use crate::domain::session::{SessionRef, SessionState};
use crate::error::{Failure, FixAction, Outcome, Report, Warning, WriteHuman};
use crate::git;
use crate::infra::proc;
use crate::providers;
use crate::store::layout::Layout;

use super::super::{discover_hall, read_manifest};
use super::base_view;
use super::lookup;
use super::request_capture;
use super::start;
use super::view;
use crate::action::Ctx;
use crate::action::linear::{self, LinearSource};

/// What `ivar session connect` needs. At least one of the two must be given.
#[derive(Debug, Clone)]
pub struct ConnectInput {
    /// The session id, or a unique prefix of one.
    pub session_id: Option<String>,
    /// Narrow the search to sessions bound to this feature.
    pub feature: Option<String>,
    /// Attach or create: with a `--feature` and no session id, take the
    /// feature's most recent session that no harness is running in, and start
    /// a fresh detached one when every candidate is busy or none exist.
    ///
    /// This is what makes `/ivar-connect <feature>` a single command with no
    /// dead end — without it, `connect` never creates and a missing session is
    /// a `Blocked` failure.
    pub create: bool,
    /// Switch the session to this context profile. Without it the session
    /// keeps the profile it has.
    pub profile: Option<String>,
    /// Do not open a T3 Code thread for a session on the `t3` provider.
    pub no_open: bool,
}

/// The session binding `connect` emits — the env-var contract of
/// docs/architecture/environment-contract.md, as data.
#[derive(Debug, Clone, Serialize)]
pub struct ConnectOutcome {
    /// The bound session's id.
    pub session_id: String,
    /// The feature the session is bound to, if it is a feature session.
    pub feature: Option<FeatureName>,
    /// The session's (re-materialised) view dir.
    pub view_dir: Utf8PathBuf,
    /// Repos the approved plan declared that this connect promoted.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub promoted: Vec<RepoName>,
    /// The Linear issue the feature is planned from; absent on disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linear: Option<LinearSource>,
}

impl WriteHuman for ConnectOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        // Callers `eval` this output, so the promotion report goes out as a
        // shell comment: visible to a human, a no-op to the shell.
        if !self.promoted.is_empty() {
            let names: Vec<&str> = self.promoted.iter().map(RepoName::as_str).collect();
            writeln!(w, "# ivar: promoted {}", names.join(", "))?;
        }
        if let Some(linear) = &self.linear {
            write!(w, "# ")?;
            linear.write_human(w)?;
        }
        writeln!(w, "export IVAR_SESSION_ID={}", self.session_id)?;
        if let Some(feature) = &self.feature {
            writeln!(w, "export IVAR_FEATURE={feature}")?;
        }
        writeln!(w, "export IVAR_SESSION_PATH={}", self.view_dir)?;
        Ok(())
    }
}

/// Re-bind to a live session: locate it, re-materialise its view dir, and
/// return the binding. Nothing is created — a session that never existed is a
/// `Blocked` failure, and an ambiguous prefix is a `Blocked` failure naming
/// the candidates.
#[expect(
    clippy::too_many_lines,
    reason = "one linear sequence: resolve, bind, materialise, warn"
)]
pub fn connect(ctx: &Ctx, input: &ConnectInput) -> Outcome<ConnectOutcome> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;

    // A switch is resolved and checked before anything is touched, so a bad
    // name leaves the session as it was.
    let switch = match input.profile.as_deref() {
        Some(name) => Some(crate::action::context::profile::resolve(
            ctx,
            &layout,
            &manifest,
            Some(name),
        )?),
        None => None,
    };

    let created = attach_or_create(ctx, &layout, input)?;
    let _repo_store = crate::action::repo::lock_store(&layout)?;
    let manifest = read_manifest(&layout)?;
    let (session, mut warnings) = match created {
        Some(report) => (report.value, report.warnings),
        None => (
            lookup::resolve(
                &layout,
                input.session_id.as_deref(),
                input.feature.as_deref(),
            )?,
            Vec::new(),
        ),
    };

    // Recording a profile needs the session's record; refuse before the view
    // is touched rather than after.
    if switch.is_some() && session.state.is_none() {
        return Err(no_record(&session));
    }

    // The feature to materialise against, if the session is feature-bound.
    // A feature session whose feature record is gone cannot be re-materialised
    // into anything — name the way back.
    let feature = match &session.feature {
        Some(name) => Some(Feature::read(&layout, name)?.ok_or_else(|| {
            Failure::blocked(
                "feature.not_found",
                format!("feature `{name}` does not exist"),
            )
            .expected("the feature this session is bound to")
            .actual(format!(
                "`{name}` has no feature.json, but a session lives under its tree"
            ))
            .fix(FixAction::safe(
                "feature.recreate",
                format!("Recreate the feature with `ivar feature create {name}`."),
            ))
        })?),
        None => None,
    };

    // Re-binding an unrestricted session to a successful partial state would
    // hand it a locked promotion; refuse before the view is re-materialised.
    if let Some(feature) = &feature {
        crate::action::feature::ensure_unrestricted_session_allowed(&layout, feature)?;
    }

    // A bad link refuses here, before the first change below.
    let linear = match &session.feature {
        Some(name) => linear::source(&layout, name)?,
        None => None,
    };

    let (promoted, promote_warnings) = match &feature {
        Some(record) => promote_declared_repos(ctx, &layout, record)?,
        None => (Vec::new(), Vec::new()),
    };
    warnings.extend(promote_warnings);
    let feature = match &session.feature {
        Some(name) if !promoted.is_empty() => Feature::read(&layout, name)?,
        _ => feature,
    };

    // The base view: cut or fast-forward the read-only base worktree of
    // every repo the feature does not promote (see `base_view`) before the
    // re-materialisation links it. Best-effort: failures only warn. The
    // `--create` path's own `session start` already prepared once; a
    // warning it reported is not repeated.
    if let Some(feature) = &feature {
        for warning in base_view::prepare(&git::System, &layout, &manifest, feature) {
            if !warnings
                .iter()
                .any(|seen| seen.code == warning.code && seen.subject == warning.subject)
            {
                warnings.push(warning);
            }
        }
    }

    // Re-materialise: repair drifted symlinks, the read-only guards, the
    // projected plan and the bootstrap instructions. A no-op when nothing
    // drifted. The provider is the session's own (its record's, or the hall's
    // default for a legacy session that predates session records) — a session
    // opened under OpenCode is re-materialised as an OpenCode session, never
    // as the hall's default provider.
    let provider = session
        .state
        .as_ref()
        .map(SessionState::provider)
        .unwrap_or_else(|| manifest.providers().default_provider());
    let materialise_report = rematerialise(
        &layout,
        &manifest,
        feature.as_ref(),
        provider,
        &session.view_dir,
        switch.as_ref(),
    )?;

    warnings.extend(materialise_report.warnings);
    if provider == Provider::T3 && !input.create && !input.no_open {
        warnings.extend(open_t3_thread(ctx, &layout, &session));
    }
    if let Some(profile) = &switch {
        warnings.extend(switch_profile(&session, provider, profile)?);
    }
    warnings.extend(request_capture::connect_warning(
        &layout, provider, &session,
    ));
    Ok(Report::with_warnings(
        ConnectOutcome {
            linear,
            session_id: session.id.to_string(),
            feature: session.feature.clone(),
            view_dir: session.view_dir,
            promoted,
        },
        warnings,
    ))
}

/// Open a new thread for `session` in the hall's T3 project. `t3` offers no way
/// to find an earlier thread, so each call from outside T3 adds one with the
/// same title and bootstrap message. A caller that is already in a T3 thread
/// continues there: a second one would coordinate the same work.
fn open_t3_thread(ctx: &Ctx, layout: &Layout, session: &SessionRef) -> Option<Warning> {
    let spec =
        super::t3_thread::thread_spec(&session.id, session.feature.as_ref(), &session.view_dir);
    if ctx.t3_thread().is_some() {
        let hint = super::t3_thread::detached_hint(&start::t3_program(), layout.root(), &spec);
        return Some(
            Warning::new(
                "session.t3_open_skipped",
                session.id.as_str(),
                format!(
                    "this ran inside a T3 Code thread, so no thread was opened and the work \
                     continues in the current one; to open another on purpose, run: {hint}"
                ),
            )
            .advisory(),
        );
    }
    let reason =
        providers::t3::host::open_thread(layout.root(), &spec.title, &spec.message).err()?;
    Some(Warning::new(
        "session.t3_open_failed",
        session.id.as_str(),
        format!(
            "{reason}; the binding is intact, retry with `ivar session connect {}`",
            session.id
        ),
    ))
}

/// Re-materialise the view. A switch goes under the new profile, before its
/// record is written; without one the view keeps the profile its record holds.
fn rematerialise(
    layout: &Layout,
    manifest: &crate::store::manifest::Manifest,
    feature: Option<&Feature>,
    provider: Provider,
    view_dir: &camino::Utf8Path,
    switch: Option<&Resolved>,
) -> Result<view::MaterialiseReport, Failure> {
    // Refused before anything is rewritten, so a refused switch leaves the
    // session as it was.
    if let Some(profile) = switch {
        crate::action::context::profile::ensure_filters_supported(profile, provider)?;
    }
    match switch {
        Some(profile) => view::materialise_under(
            layout,
            manifest,
            feature,
            provider,
            view_dir,
            profile.recorded_name().as_deref(),
        ),
        None => view::materialise(layout, manifest, feature, provider, view_dir),
    }
}

/// Record `profile` as the session's own and take a new snapshot under its
/// hash, so the session's history says which configuration each inventory
/// used. Nothing is written when the session already holds that profile, which
/// is the case for a session `--create` just started under it.
fn switch_profile(
    session: &SessionRef,
    provider: Provider,
    profile: &Resolved,
) -> Result<Option<Warning>, Failure> {
    let Some(mut state) = session.state.clone() else {
        return Err(no_record(session));
    };
    let recorded = profile.recorded_name();
    if state.profile == recorded {
        return Ok(None);
    }
    state.profile = recorded;
    state.write(&session.view_dir)?;
    Ok(crate::action::context::snapshot::on_session_start(
        &session.view_dir,
        session.id.as_str(),
        provider,
        &profile.hash,
    ))
}

/// A session with no record (it predates them) cannot hold a profile.
fn no_record(session: &SessionRef) -> Failure {
    Failure::blocked(
        "context.session_has_no_record",
        format!(
            "session `{}` has no state.json to record a profile in",
            session.id
        ),
    )
    .expected("a session started by this ivar")
    .actual("a view dir without a readable record")
    .fix(FixAction::safe(
        "context.start_again",
        "Start a new session with `ivar session start --profile <name>`.",
    ))
}

/// The `--create` path: the feature's most recent **free** session, or a fresh
/// detached one.
///
/// `None` means this is an ordinary lookup — `--create` was not asked for, or a
/// session id was given, which names one session exactly and leaves nothing to
/// choose.
///
/// "Free" is decided by the session's own harness binary, not by any process
/// at all: whenever an agent runs this, `ivar` and its shell are themselves
/// sitting inside a View Dir, so a process-agnostic check would report the
/// caller's own session as busy. A session whose record is unreadable is not a
/// candidate — `session prune` owns those.
fn attach_or_create(
    ctx: &Ctx,
    layout: &Layout,
    input: &ConnectInput,
) -> Result<Option<Report<SessionRef>>, Failure> {
    if !input.create || input.session_id.is_some() {
        return Ok(None);
    }
    let Some(feature) = input.feature.as_deref() else {
        return Ok(None);
    };
    let name = FeatureName::new(feature)?;
    // A bad link refuses here, before a session is started for it.
    linear::source(layout, &name)?;

    for session in lookup::by_recency(layout, &name)? {
        let Some(state) = session.state.as_ref() else {
            continue;
        };
        let binary = providers::launch_contract(state.provider()).binary;
        if !proc::is_program_running_in(&session.view_dir, binary) {
            return Ok(Some(Report::new(session)));
        }
    }

    // Every candidate is busy, or there are none. Detached: the caller is
    // already an agent — it wants the View Dir and the bindings, not a second
    // provider launched underneath it.
    let started = start::start(
        ctx,
        start::StartInput {
            feature: Some(feature.to_owned()),
            resume: false,
            provider: None,
            detached: true,
            relay: false,
            prompt: None,
            profile: input.profile.clone(),
            capture: false,
        },
    )?;
    let warnings = started.warnings;
    let session = lookup::resolve(layout, Some(&started.value.session_id), Some(feature))?;
    Ok(Some(Report::with_warnings(session, warnings)))
}

/// Promote every repo the **approved** plan declares that is not promoted yet.
///
/// A repo that fails to promote is a warning, not a refused connect: a
/// half-promoted session is recoverable with `ivar feature promote`, a
/// refused connect blocks all work.
fn promote_declared_repos(
    ctx: &Ctx,
    layout: &Layout,
    feature: &Feature,
) -> Result<(Vec<RepoName>, Vec<Warning>), Failure> {
    if crate::action::plan::effective_plan_gate(layout, &feature.name)? != GateState::Approved {
        return Ok((Vec::new(), Vec::new()));
    }
    let declared = crate::action::plan::plan_declared_repos(layout, &feature.name)?;
    if declared.is_empty() {
        let warnings = if feature.promotions.is_empty() {
            vec![Warning::new(
                "connect.no_repos_declared",
                feature.name.as_str(),
                format!(
                    "the approved plan declares no `repos:` and nothing is promoted; run `ivar feature promote {} <repo>` for each repo this feature edits",
                    feature.name
                ),
            )]
        } else {
            Vec::new()
        };
        return Ok((Vec::new(), warnings));
    }

    let mut promoted = Vec::new();
    let mut warnings = Vec::new();
    for repo in declared
        .into_iter()
        .filter(|repo| !feature.is_promoted(repo))
    {
        match promote::promote(
            ctx,
            PromoteInput {
                feature: feature.name.to_string(),
                repo: repo.to_string(),
                base: None,
            },
        ) {
            Ok(report) => {
                warnings.extend(report.warnings);
                promoted.push(repo);
            }
            Err(failure) => warnings.push(Warning::new(
                "connect.promote_failed",
                repo.as_str(),
                format!(
                    "could not promote `{repo}`: {}: {}; run `ivar feature promote {} {repo}` once that is fixed",
                    failure.code, failure.what, feature.name
                ),
            )),
        }
    }
    Ok((promoted, warnings))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/session/connect.rs"]
mod tests;
