//! The resumable steps of a conversion, and the `.converting` marker that
//! says one is in flight.

use camino::Utf8PathBuf;
use serde::{Deserialize, Serialize};

use super::ConvertOutcome;
use crate::action::session::{base_view, view};
use crate::domain::feature::Feature;
use crate::domain::name::{FeatureName, SessionId};
use crate::domain::session::{SessionState, rfc3339_now};
use crate::error::{Failure, FixAction, Outcome, Report};
use crate::git;
use crate::infra::{fs, json};
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

/// The marker file's name, under the destination feature's directory.
const CONVERTING_FILE: &str = ".converting";

/// The transition record of an in-flight conversion.
///
/// `step` is not used to drive resume — disk state is the truth, and every
/// step below is idempotent — but it documents how far the interrupted run
/// got, which is what a human reading `.converting` wants to see.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Transition {
    /// The session being converted.
    pub(super) session_id: SessionId,
    /// The View Dir's path before the move — where resume looks for the
    /// session first (it may already be gone if the move completed).
    pub(super) source: Utf8PathBuf,
    /// The feature the session is being bound to.
    pub(super) feature: FeatureName,
    /// How far the interrupted run got.
    pub(super) step: Step,
}

/// Which phase an in-flight conversion is in. Diagnostic only — see
/// [`Transition`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Step {
    /// About to lift discovery.md from the session view dir into the feature root.
    LiftDiscovery,
    /// About to move the View Dir.
    MoveSession,
    /// About to bind the session state.
    UpdateState,
    /// About to re-materialise the View Dir for the target feature.
    Rematerialize,
}

/// Resume an interrupted conversion. The marker's record is authoritative —
/// the session's location on disk decides which steps still need to run.
pub(super) fn resume(
    layout: &Layout,
    manifest: &Manifest,
    feature_name: &FeatureName,
    transition: Transition,
) -> Outcome<ConvertOutcome> {
    // The destination feature must still exist — rematerialising a view dir
    // needs its promotion record.
    let feature = Feature::read(layout, feature_name)?.ok_or_else(|| {
        Failure::blocked(
            "feature.not_found",
            format!("feature `{feature_name}` does not exist"),
        )
        .expected("the feature an interrupted conversion was targeting")
        .actual("its feature.json is gone")
        .fix(FixAction::safe(
            "feature.recreate",
            format!("Recreate the feature with `ivar feature create {feature_name}`, then retry."),
        ))
    })?;
    run_conversion(layout, manifest, feature_name, &feature, transition)
}

/// The conversion steps, in order. Each is idempotent and re-derived from
/// disk, so a retry after any interruption picks up exactly where the last
/// run stopped.
pub(super) fn run_conversion(
    layout: &Layout,
    manifest: &Manifest,
    feature_name: &FeatureName,
    feature: &Feature,
    mut transition: Transition,
) -> Outcome<ConvertOutcome> {
    let dest = layout.feature_session(feature_name, &transition.session_id);

    // Step 0 — lift discovery doc from the session view dir into the feature root,
    // if one was created during discovery. Idempotent over all (source, dest) states:
    // (true, _) => move source into dest.
    // (false, true) => already moved on a prior attempt before the transition step advanced.
    // (false, false) => legal no-op because a session may convert without having written
    // a discovery doc (unlike MoveSession, where missing view dirs at both source and dest
    // is an unrecoverable failure).
    if transition.step == Step::LiftDiscovery {
        let source_doc = transition.source.join("discovery.md");
        let dest_doc = layout.discovery_doc(feature_name);

        match (fs::is_file(&source_doc)?, fs::is_file(&dest_doc)?) {
            (true, _) => {
                let Some(parent) = dest_doc.parent() else {
                    return Err(Failure::failed(
                        "session.convert_no_parent",
                        format!("`{dest_doc}` has no parent directory"),
                    ));
                };
                fs::ensure_dir(parent)?;
                fs::rename(&source_doc, &dest_doc)?;
            }
            (false, true) => {}
            (false, false) => {}
        }

        transition.step = Step::MoveSession;
        write_transition(layout, feature_name, &transition)?;
    }

    // Step 1 — move the View Dir into the feature's session tree. Resume
    // handles the crash-after-move case: the source is gone and the
    // destination exists, so there is nothing to move.
    if transition.step == Step::MoveSession {
        match (fs::is_dir(&transition.source)?, fs::is_dir(&dest)?) {
            (true, _) => {
                let Some(parent) = dest.parent() else {
                    return Err(Failure::failed(
                        "session.convert_no_parent",
                        format!("`{dest}` has no parent directory"),
                    ));
                };
                fs::ensure_dir(parent)?;
                fs::rename(&transition.source, &dest)?;
            }
            (false, true) => {}
            (false, false) => {
                return Err(Failure::failed(
                    "session.convert_missing_view_dir",
                    format!(
                        "the session's view dir is neither at `{}` nor `{dest}`",
                        transition.source
                    ),
                )
                .expected("the session's view dir, before or after the move")
                .actual("both paths are absent")
                .fix(FixAction::safe(
                    "session.start_fresh",
                    "Start a fresh session — this one's view dir cannot be recovered.",
                )));
            }
        }
        transition.step = Step::UpdateState;
        write_transition(layout, feature_name, &transition)?;
    }

    // Step 2 — bind the session's record to the feature. `started_at` and
    // `provider` were carried along by the move and are preserved untouched.
    if transition.step == Step::UpdateState {
        let mut state = SessionState::read(&dest)?.ok_or_else(|| {
            Failure::blocked(
                "session.state_missing",
                format!("session `{}` has no session record", transition.session_id),
            )
            .expected("a session with a `state.json` in its view dir")
            .actual("the view dir exists but no state.json does")
            .fix(FixAction::safe(
                "session.start_fresh",
                "Start a fresh session instead — conversion needs the session's record.",
            ))
        })?;
        state.bind(feature_name.clone(), rfc3339_now());
        state.write(&dest)?;
        transition.step = Step::Rematerialize;
        write_transition(layout, feature_name, &transition)?;
    }

    // Step 3 — rebuild the View Dir for the target feature, and clear the
    // transition: the conversion is complete. The provider comes from the
    // session's own record, which the move carried along untouched — a
    // discovery session keeps the provider it started under.
    let mut warnings = Vec::new();
    if transition.step == Step::Rematerialize {
        let provider = SessionState::read(&dest)?
            .ok_or_else(|| {
                Failure::blocked(
                    "session.state_missing",
                    format!("session `{}` has no session record", transition.session_id),
                )
                .expected("a session with a `state.json` in its view dir")
                .actual("the view dir exists but no state.json does")
                .fix(FixAction::safe(
                    "session.start_fresh",
                    "Start a fresh session instead — conversion needs the session's record.",
                ))
            })?
            .provider();
        // The target feature's base view, cut or fast-forwarded before the
        // View Dir is rebuilt to link it. Best-effort: warnings only.
        warnings.extend(base_view::prepare(&git::System, layout, manifest, feature));
        warnings
            .extend(view::materialise(layout, manifest, Some(feature), provider, &dest)?.warnings);
        fs::remove_file(&transition_path(layout, feature_name))?;
    }

    Ok(Report::with_warnings(
        ConvertOutcome {
            session_id: transition.session_id.to_string(),
            feature: feature_name.clone(),
            view_dir: dest,
        },
        warnings,
    ))
}

/// `.features/<feature>/.converting` — the transition marker for that feature.
pub(super) fn transition_path(layout: &Layout, feature: &FeatureName) -> Utf8PathBuf {
    layout.feature_dir(feature).join(CONVERTING_FILE)
}

/// Read the transition marker for `feature`. `Ok(None)` when none is pending.
fn read_transition(layout: &Layout, feature: &FeatureName) -> Result<Option<Transition>, Failure> {
    json::read(&transition_path(layout, feature)).map_err(Failure::from)
}

/// Write the transition marker for `feature`, atomically, in canonical form.
pub(super) fn write_transition(
    layout: &Layout,
    feature: &FeatureName,
    transition: &Transition,
) -> Result<(), Failure> {
    json::write_canonical(&transition_path(layout, feature), transition).map_err(Failure::from)
}

/// Find a pending transition for `session_id`, whichever feature owns it.
///
/// `session convert` no longer receives a feature name, so the marker can
/// no longer be read directly. Every feature is checked instead, and the
/// one whose marker names this session wins. `session_id` may be a prefix,
/// matching `lookup::resolve`.
pub(super) fn find_pending_transition(
    layout: &Layout,
    session_id: &str,
) -> Result<Option<(FeatureName, Transition)>, Failure> {
    let features_dir = layout.features_dir();
    if !fs::is_dir(&features_dir)? {
        return Ok(None);
    }
    let mut matches = Vec::new();
    for entry in fs::read_dir(&features_dir)? {
        let Some(basename) = entry.file_name() else {
            continue;
        };
        let Ok(name) = FeatureName::new(basename) else {
            continue;
        };
        if let Some(transition) = read_transition(layout, &name)?
            .filter(|t| t.session_id.as_str().starts_with(session_id))
        {
            matches.push((name, transition));
        }
    }
    match matches.len() {
        0 => Ok(None),
        1 => Ok(matches.pop()),
        count => Err(Failure::blocked(
            "session.prefix_ambiguous",
            format!("session prefix `{session_id}` matches {count} pending conversions"),
        )
        .expected("a full session id or unique prefix")
        .actual("more than one pending conversion matches")
        .fix(FixAction::safe(
            "session.use_longer_prefix",
            "Use the full session id, or enough characters to identify one pending conversion.",
        ))),
    }
}
