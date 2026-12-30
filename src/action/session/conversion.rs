//! `ivar session convert` — one-way conversion of a discovery session into a
//! feature session.
//!
//! Valhalla's **Session Conversion**: bind a discovery session (no feature)
//! to an existing feature, moving its View Dir from `.sessions/<id>/` to
//! `.features/<feature>/sessions/<id>/` and rebuilding the symlinks for the
//! target feature. The Session ID, provider, and original `started_at` are
//! preserved — the session's `state.json` moves with the directory.
//!
//! # The transition state
//!
//! Conversion is not atomic, so an interrupted run must not leave the session
//! in an ambiguous half-moved condition. Before any step runs, a `.converting`
//! marker is written under the destination feature's directory
//! (`.features/<feature>/.converting`) naming the session, its source path,
//! and the feature. On retry, the marker is detected first and the conversion
//! is resumed: every step is idempotent and re-derived from disk, so "resume
//! from the last completed step" falls out of re-running them.
//!
//! Once converted, a session can never revert to discovery: a second convert
//! of the same session is refused.

use std::io;

use camino::Utf8PathBuf;
use serde::Serialize;

use crate::domain::feature::Feature;
use crate::domain::name::FeatureName;
use crate::error::{Failure, FixAction, Outcome, Report, Warning, WriteHuman};
use crate::store::layout::Layout;

use super::super::{discover_hall, read_manifest};
use super::lookup;
use crate::action::Ctx;

use owner::find_owning_feature_name;
use transition::{
    Step, Transition, find_pending_transition, resume, run_conversion, write_transition,
};

mod owner;
mod transition;

/// What `ivar session convert` needs.
#[derive(Debug, Clone)]
pub struct ConvertInput {
    /// The discovery session's id, or a unique prefix of one.
    ///
    /// No feature is named: conversion promotes the name the session
    /// already has, found through the discovery doc that lists this
    /// session (ADR-0002, D9). Renaming at promotion would orphan a name
    /// already written into branches, commits, and issues.
    pub session_id: String,
}

/// What `ivar session convert` did.
#[derive(Debug, Clone, Serialize)]
pub struct ConvertOutcome {
    /// The session's id — unchanged by conversion.
    pub session_id: String,
    /// The feature the session is now bound to.
    pub feature: FeatureName,
    /// The session's new view dir, under the feature's session tree.
    pub view_dir: Utf8PathBuf,
}

impl WriteHuman for ConvertOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(
            w,
            "Converted session `{}` to feature `{}`. View dir: {}",
            self.session_id, self.feature, self.view_dir
        )
    }
}

/// Convert a discovery session into a feature session.
///
/// `Blocked` when the session is not a discovery session (already converted),
/// when the destination feature does not exist, or when the session cannot be
/// located. `Failed` when a step breaks mid-flight — the `.converting` marker
/// then lets the next attempt resume.
pub fn convert(ctx: &Ctx, input: &ConvertInput) -> Outcome<ConvertOutcome> {
    let layout = discover_hall(ctx)?;
    let _repo_store = crate::action::repo::lock_store(&layout)?;
    let manifest = read_manifest(&layout)?;

    // 1. An interrupted conversion? Resume it first, before anything reads
    //    the session's location — a half-moved session already sits under
    //    its destination feature, so every check below would misread it as
    //    already bound. The marker wins, as it did when the feature was an
    //    argument; the only change is that the name is now found by
    //    scanning for the marker rather than taken from the caller.
    if let Some((feature_name, transition)) = find_pending_transition(&layout, &input.session_id)? {
        let outcome = resume(&layout, &manifest, &feature_name, transition)?;
        return Ok(mark_discovery_converted(&layout, &feature_name, outcome));
    }

    // 2. Locate the session and verify it is a discovery session.
    let session = resolve_discovery_session(&layout, &input.session_id)?;

    // The name is the session's, not the caller's: find the discovery doc
    // that lists this session. Conversion promotes a name; it never
    // chooses one (ADR-0002, D9).
    let feature_name = find_owning_feature_name(ctx, &layout, &session.id)?;

    // 3. The feature is created when it does not exist. Under D9 that is
    //    the normal case: the discovery came first, and conversion is what
    //    promotes it. An existing feature of the same name is bound as-is
    //    (D3: the reverse order is allowed too).
    let feature = ensure_target_feature(ctx, &layout, &feature_name)?;

    // Converting a discovery session into an unrestricted feature session
    // must not hand it a locked promotion; refused before the transition
    // marker or any view move.
    crate::action::feature::ensure_unrestricted_session_allowed(&layout, &feature)?;

    // 4. Record the transition, then run the (idempotent, resumable) steps.
    let transition = Transition {
        session_id: session.id.clone(),
        source: session.view_dir,
        feature: feature_name.clone(),
        step: Step::LiftDiscovery,
    };
    write_transition(&layout, &feature_name, &transition)?;
    let outcome = run_conversion(&layout, &manifest, &feature_name, &feature, transition)?;
    Ok(mark_discovery_converted(&layout, &feature_name, outcome))
}

fn resolve_discovery_session(
    layout: &Layout,
    session_id: &str,
) -> Result<crate::domain::session::SessionRef, Failure> {
    let session = lookup::resolve(layout, Some(session_id), None)?;
    let state = session.state.as_ref().ok_or_else(|| {
        Failure::blocked(
            "session.state_missing",
            format!("session `{}` has no session record", session.id),
        )
        .expected("a session with a `state.json` in its view dir")
        .actual("the view dir exists but no state.json does")
        .fix(FixAction::safe(
            "session.start_fresh",
            "Start a fresh session instead — conversion needs the session's record.",
        ))
    })?;
    if session.feature.is_some() || !state.is_discovery() {
        return Err(Failure::blocked(
            "session.convert_already_bound",
            format!("session `{}` is already bound to a feature", session.id),
        )
        .expected("a discovery session (no feature bound)")
        .actual(format!(
            "the session is bound to `{}`",
            session
                .feature
                .as_ref()
                .map_or("an unknown feature", |f| f.as_str())
        ))
        .fix(FixAction::safe(
            "session.convert_once",
            "Conversion is one-way; a bound session cannot be converted again.",
        )));
    }
    Ok(session)
}

fn ensure_target_feature(
    ctx: &Ctx,
    layout: &Layout,
    feature_name: &FeatureName,
) -> Result<Feature, Failure> {
    match Feature::read(layout, feature_name)? {
        Some(feature) => Ok(feature),
        None => {
            crate::action::feature::create::create(
                ctx,
                crate::action::feature::create::CreateInput {
                    name: feature_name.as_str().to_owned(),
                    branch: None,
                    base: None,
                    parent: None,
                    via: None,
                    strategy: None,
                },
            )?;
            Feature::read(layout, feature_name)?.ok_or_else(|| {
                Failure::failed(
                    "session.convert_feature_vanished",
                    format!("created feature `{feature_name}` but could not read it back"),
                )
            })
        }
    }
}

/// Mark a successfully completed conversion in the discovery doc.
///
/// A failure here must not undo a completed conversion — the session is
/// already bound — so it is reported as a warning, not an error.
fn mark_discovery_converted(
    layout: &Layout,
    feature_name: &FeatureName,
    mut outcome: Report<ConvertOutcome>,
) -> Report<ConvertOutcome> {
    let path = layout.discovery_doc(feature_name);
    let marked = crate::action::discovery::close::close_at(
        &path,
        feature_name,
        crate::domain::discovery::DiscoveryStatus::Converted,
    );
    if let Err(failure) = marked {
        outcome.warnings.push(Warning::new(
            "discovery.mark_converted_failed",
            feature_name.as_str().to_owned(),
            format!(
                "converted, but could not mark the discovery doc: {}",
                failure.what
            ),
        ));
    }
    outcome
}

#[cfg(test)]
#[path = "../../../tests/unit/action/session/conversion.rs"]
mod tests;
