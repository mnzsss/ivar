//! `ivar plan approve <gate>` and `ivar plan invalidate <gate>` — the three
//! approval gates.
//!
//! # The gates
//!
//! Each feature's SPDD lifecycle has three gates — Requirements, Analysis,
//! and Plan — crossed in that order. A gate is crossed by an
//! explicit `plan approve`, which records a SHA-256 fingerprint of the
//! artifact's content. Crossing a gate requires the gate immediately upstream
//! to be approved first; Requirements is the root of the chain and is always
//! approvable.
//!
//! # Invalidation
//!
//! An approval is void the moment its artifact's content changes — the stored
//! fingerprint no longer matches the file. `approve` reconciles the stored
//! state against the current files before doing anything else, and every
//! drift it finds invalidates that gate **and everything downstream of it**:
//! changing `requirements.md` sets Analysis and Plan to `NeedsRevision`. This
//! is the CONTEXT.md contract — "a gate once crossed
//! blocks edits to its artifact unless the gate is invalidated by a change to
//! an upstream artifact". The gates cannot stop a human from editing Markdown;
//! what they do is refuse to keep treating the artifact as approved once its
//! content has moved. The reconciliation is persisted even when the approval
//! itself is then refused, so an invalidated state is never left on disk
//! pretending an approval still stands.
//!
//! `plan invalidate` is the explicit half of the same rule: the human
//! declaring "I am revising this artifact" before the edit lands. It marks the
//! gate and everything downstream `NeedsRevision` and clears their
//! fingerprints, without requiring a content change first. It is idempotent —
//! invalidating an already-invalidated gate changes nothing. Drift detection
//! is `approve`'s job; `invalidate` never re-reads the artifacts.
//!
//! # Artifacts
//!
//! Requirements, Analysis, and Plan fingerprint their own committed Markdown
//! file under `plans/<feature>/`. A gate whose file was never written is not a
//! gate at all: `approve` skips absent upstream artifacts, so a small change
//! can carry a `plan.md` alone. An upstream artifact that *exists* and is not
//! approved still blocks — see [`first_blocking_upstream`].
//!
//! # Persistence
//!
//! The state lives at `features/<feature>/planning/approvals.json` (schema
//! v2, `Policy::Local` — gitignored, and carried to the same human's other
//! machines only by the feature's snapshot, ADR-0013). An absent file means no
//! gate has ever been crossed. v2 is what dropped the retired fourth record;
//! `store::feature` migrates a v1 file before this module sees it.

use std::io;

use camino::Utf8PathBuf;
use serde::Serialize;

use crate::action::plan::identity::PlanIdentity;
use crate::domain::feature::{ApprovalState, Gate, GateState};
use crate::domain::name::FeatureName;
use crate::error::{Failure, FixAction, Outcome, Report, WriteHuman};
use crate::infra::fs;
use crate::store::layout::Layout;

use self::plan_checks::{require_known_repos, require_runnable_commands};
use super::super::discover_hall;
use crate::action::{Ctx, linear};

mod plan_checks;

/// What `ivar plan approve` needs.
#[derive(Debug, Clone)]
pub struct ApproveInput {
    /// The feature whose gate to approve.
    pub feature: String,
    /// The gate to approve, as [`Gate::parse`] understands it.
    pub gate: String,
}

/// What `ivar plan approve` did.
#[derive(Debug, Clone, Serialize)]
pub struct ApproveOutcome {
    /// The hall root this ran against.
    pub root: Utf8PathBuf,
    /// The feature.
    pub feature: FeatureName,
    /// The gate that was approved.
    pub gate: Gate,
    /// The full approval state after the transition — the gate itself, and
    /// any gates the reconciliation just invalidated.
    pub approvals: ApprovalState,
    /// The gates this feature actually has, in lifecycle order. See
    /// [`visible_gates`].
    pub visible: Vec<Gate>,
    /// The Analysis gate was approved while no `memory_query` ran in the
    /// feature's sessions.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub analysis_without_query: bool,
}

impl WriteHuman for ApproveOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(w, "Approved `{}` for feature `{}`", self.gate, self.feature)?;
        if self.analysis_without_query {
            writeln!(
                w,
                "note: no memory_query ran in `{}`'s sessions before this approval; query memory and record what applies under \"Conhecimento prévio\" in analysis.md",
                self.feature
            )?;
        }
        write_gates(w, &self.approvals, &self.visible)
    }
}

/// What `ivar plan invalidate` needs.
#[derive(Debug, Clone)]
pub struct InvalidateInput {
    /// The feature whose gate to invalidate.
    pub feature: String,
    /// The gate under revision, as [`Gate::parse`] understands it.
    pub gate: String,
}

/// What `ivar plan invalidate` did.
#[derive(Debug, Clone, Serialize)]
pub struct InvalidateOutcome {
    /// The hall root this ran against.
    pub root: Utf8PathBuf,
    /// The feature.
    pub feature: FeatureName,
    /// The gate the human declared under revision.
    pub gate: Gate,
    /// The gates this run actually flipped to `NeedsRevision` — the gate and
    /// its downstream, minus any already there. Empty when the run was a
    /// no-op.
    pub cascaded: Vec<Gate>,
    /// The full approval state after the transition.
    pub approvals: ApprovalState,
    /// The gates this feature actually has, in lifecycle order. See
    /// [`visible_gates`].
    pub visible: Vec<Gate>,
}

impl WriteHuman for InvalidateOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(
            w,
            "Invalidated `{}` for feature `{}`",
            self.gate, self.feature
        )?;
        write_gates(w, &self.approvals, &self.visible)
    }
}

/// Cross `gate` for `input.feature`, recording the artifact's current content
/// fingerprint.
///
/// Blocked when the feature does not exist, the gate name is unknown, the
/// gate's artifact has not been written, or the gate upstream of it is not
/// approved. Before any of that is checked, the stored state is reconciled
/// against the current files — an approved gate whose artifact changed is
/// invalidated, cascading downstream — so an approval never stands on content
/// that has moved.
pub fn approve(ctx: &Ctx, input: ApproveInput) -> Outcome<ApproveOutcome> {
    let layout = discover_hall(ctx)?;
    let (feature, gate, mut approvals) = open_approvals(&layout, input.feature, &input.gate)?;

    // Drift first — and persist it before any refusal below: an approval must
    // never stand on content that has moved, and a refused approval still has
    // to leave the recorded state honest for the next inspection.
    let drifted = reconcile(&mut approvals, &layout, &feature)?;
    if drifted {
        approvals.write(&layout, &feature)?;
    }

    let path = super::artifact_path(&layout, &feature, gate);
    let missing_artifact = || {
        Failure::blocked(
            "plan.artifact_missing",
            format!("`{}` does not exist", path),
        )
        .expected("the gate's SPDD artifact to have been written")
        .actual(format!("no artifact for the `{gate}` gate"))
        .fix(FixAction::safe(
            "plan.create_first",
            format!(
                "Write the artifact, then approve again. `ivar plan create {feature}` scaffolds it."
            ),
        ))
    };
    if !fs::is_file(&path)? {
        return Err(missing_artifact());
    }

    if let Some(blocking) = super::first_blocking_upstream(&approvals, &layout, &feature, gate)? {
        return Err(Failure::blocked(
            "plan.upstream_not_approved",
            format!(
                "cannot approve `{gate}` for `{feature}`: the upstream gate `{blocking}` is written but not approved"
            ),
        )
        .expected(format!(
            "every written upstream gate to be approved first; `{blocking}` is not"
        ))
        .actual(format!(
            "`{blocking}` is {}",
            approvals.state(blocking).unwrap_or(GateState::Pending)
        ))
        .fix(FixAction::safe(
            "plan.approve_upstream",
            format!("Approve it first: `ivar plan approve {feature} {blocking}`."),
        )));
    }

    let fingerprint = if gate == Gate::Plan {
        let repos = require_known_repos(&layout, &feature)?;
        require_runnable_commands(&layout, &feature, &repos)?;

        let plan = fs::read_text(&path)?.ok_or_else(missing_artifact)?;
        let packets = super::identity::read_packets(&layout.plan_dir(&feature).join("tasks"))?;
        super::lint::require_structural_packets(&plan, &packets)?;
        PlanIdentity::from_sources(&plan, &packets).fingerprint
    } else {
        super::artifact_fingerprint(&layout, &feature, gate)?.ok_or_else(missing_artifact)?
    };

    let warnings = linear::require_unchanged(ctx, &layout, &feature, gate, "plan approve")?
        .record(&layout, &feature)?;

    approvals.set(gate, GateState::Approved, Some(fingerprint));
    approvals.write(&layout, &feature)?;
    let analysis_without_query = gate == Gate::Analysis
        && crate::action::memory::review::analysis_queried(&layout, &feature) == Some(false);

    let visible = visible_gates(&approvals, &layout, &feature)?;
    Ok(Report::with_warnings(
        ApproveOutcome {
            root: layout.root().to_path_buf(),
            feature,
            gate,
            approvals,
            visible,
            analysis_without_query,
        },
        warnings,
    ))
}

/// Declare `gate` under revision for `input.feature`: mark it and everything
/// downstream `NeedsRevision` and clear their fingerprints.
///
/// Unlike [`approve`], this never reads the artifacts — it is the explicit
/// "I am revising this" declaration, so it works even when the artifact is
/// unchanged or missing. Idempotent: re-running on the same state changes
/// nothing and reports an empty [`InvalidateOutcome::cascaded`].
pub fn invalidate(ctx: &Ctx, input: InvalidateInput) -> Outcome<InvalidateOutcome> {
    let layout = discover_hall(ctx)?;
    let (feature, gate, mut approvals) = open_approvals(&layout, input.feature, &input.gate)?;

    let already_needs_revision: Vec<Gate> = approvals
        .gates
        .iter()
        .filter(|record| record.state == GateState::NeedsRevision)
        .map(|record| record.gate)
        .collect();

    approvals.invalidate_from(gate);

    let cascaded: Vec<Gate> = gate
        .and_downstream()
        .iter()
        .copied()
        .filter(|downstream| !already_needs_revision.contains(downstream))
        .collect();

    approvals.write(&layout, &feature)?;

    let visible = visible_gates(&approvals, &layout, &feature)?;
    Ok(Report::new(InvalidateOutcome {
        root: layout.root().to_path_buf(),
        feature,
        gate,
        cascaded,
        approvals,
        visible,
    }))
}

/// Block when the feature does not exist — approvals belong to features.
/// Parse `feature`/`gate`, confirm the feature exists and is not fully
/// integrated, and load its approvals — the preamble `approve` and
/// `invalidate` both run before touching a gate's state.
fn open_approvals(
    layout: &Layout,
    feature_raw: String,
    gate_raw: &str,
) -> Result<(FeatureName, Gate, ApprovalState), Failure> {
    let feature = FeatureName::new(feature_raw)?;
    let gate = Gate::parse(gate_raw)?;

    require_feature(layout, &feature)?;

    let feature_record =
        crate::domain::feature::Feature::read(layout, &feature)?.ok_or_else(|| {
            Failure::blocked(
                "plan.feature_vanished",
                format!("feature `{feature}` has a directory but no feature.json"),
            )
        })?;
    crate::action::feature::ensure_not_fully_integrated(layout, &feature_record)?;

    let approvals = super::load_approvals(layout, &feature)?;
    Ok((feature, gate, approvals))
}

pub(super) fn require_feature(layout: &Layout, feature: &FeatureName) -> Result<(), Failure> {
    if fs::is_dir(&layout.feature_dir(feature))? {
        return Ok(());
    }
    Err(Failure::blocked(
        "plan.feature_not_found",
        format!("feature `{feature}` does not exist"),
    )
    .expected("an existing feature to approve gates for")
    .actual(format!("`{feature}` has no feature directory"))
    .fix(FixAction::safe(
        "feature.create_first",
        format!("Create the feature first with `ivar feature create {feature}`."),
    )))
}

/// Re-check every approved gate against the files as they are now, in two
/// passes.
///
/// **Content.** Every gate whose fingerprint no longer matches its artifact is
/// invalidated, cascading downstream. An artifact that has vanished counts as
/// changed.
///
/// **Shape.** Every gate whose approval no longer holds because an upstream
/// artifact has since been written and left unapproved is invalidated too —
/// see [`super::incoherent_approvals`]. A gate crossed while its upstream did
/// not exist was crossed honestly; it stops being honest the moment the
/// upstream shows up.
///
/// Only an unreadable file is an error — neither kind of drift ever is.
/// Returns whether any gate was invalidated, so the caller can persist the
/// corrected state even when the operation it is part of is about to be
/// refused.
fn reconcile(
    approvals: &mut ApprovalState,
    layout: &Layout,
    feature: &FeatureName,
) -> Result<bool, Failure> {
    let fixed = super::reconciled(approvals, layout, feature)?;
    let changed = fixed != *approvals;
    *approvals = fixed;
    Ok(changed)
}

/// The one gate-state rendering, shared by both outcomes: one line per gate
/// the feature actually has, lifecycle order, states padded into a column.
///
/// `visible` is what keeps this surface honest for a feature that took the
/// short path. `approvals` always carries a record per gate — `normalize`
/// makes sure of it — so rendering it whole would announce `requirements
/// pending` for a gate the feature deliberately does not have, and send the
/// next reader off to write an artifact nobody wants. `ivar plan status` omits
/// those; so does this.
fn write_gates(
    w: &mut impl io::Write,
    approvals: &ApprovalState,
    visible: &[Gate],
) -> io::Result<()> {
    for record in &approvals.gates {
        if !visible.contains(&record.gate) {
            continue;
        }
        writeln!(w, "  {:<16} {}", record.gate, record.state)?;
    }
    Ok(())
}

/// The gates `feature` actually has: every gate whose artifact is on disk,
/// plus every gate that was crossed at some point, even if its artifact has
/// since vanished.
///
/// The second half is the same conjunction `ivar plan status` turns on: a gate
/// that was approved and whose file was then deleted must stay visible as
/// drift, never quietly disappear.
fn visible_gates(
    approvals: &ApprovalState,
    layout: &Layout,
    feature: &FeatureName,
) -> Result<Vec<Gate>, Failure> {
    let mut visible = Vec::new();
    for gate in Gate::ALL {
        let crossed = approvals
            .state(gate)
            .is_some_and(|state| state != GateState::Pending);
        if crossed || super::artifact_exists(layout, feature, gate)? {
            visible.push(gate);
        }
    }
    Ok(visible)
}

#[cfg(test)]
#[path = "../../../tests/unit/action/plan/approve.rs"]
mod tests;
