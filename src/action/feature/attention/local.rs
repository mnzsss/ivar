//! Attention items read from the feature's own records: approval gates, the
//! run, integration evidence and local review comments.

use super::sink::{Finding, Sink};
use super::{AttentionOwner, AttentionState};
use crate::action::feature::deliver::run_gate::evaluate_run;
use crate::action::feature::relations::TreeEntry;
use crate::action::plan::identity::PlanIdentity;
use crate::domain::feature::{
    ApprovalState, DeliveryAction, DeliveryRepo, Feature, FeatureIntegrationState, Gate, GateState,
    RunGate, RunStatus,
};
use crate::domain::name::RepoName;
use crate::git::Git;
use crate::store::feature::run::history;
use crate::store::layout::Layout;
use crate::store::review::{CommentStatus, ReviewComments};

/// The first gate (upstream first) that is not approved. An approval record
/// that cannot be read is `unknown`, never approved.
pub(super) fn gate_items(layout: &Layout, entry: &TreeEntry, sink: &mut Sink) {
    let approvals = match ApprovalState::read(layout, &entry.feature) {
        Ok(approvals) => approvals,
        Err(_) => {
            sink.push(
                entry.depth,
                Finding::new(
                    (
                        "attention.gate_unreadable",
                        AttentionState::Unknown,
                        AttentionOwner::Unknown,
                        format!(
                            "repair the approval record of `{}`: ivar doctor",
                            entry.feature
                        ),
                    ),
                    &entry.feature,
                ),
            );
            return;
        }
    };
    for gate in Gate::ALL {
        let state = approvals
            .as_ref()
            .and_then(|a| a.state(gate))
            .unwrap_or(GateState::Pending);
        if state != GateState::Approved {
            // An approval record carries no timestamp, so there is no age.
            sink.push(
                entry.depth,
                Finding::new(
                    (
                        "attention.gate_pending",
                        AttentionState::NeedsHuman,
                        AttentionOwner::Human,
                        format!(
                            "review the {gate} and approve it: ivar plan approve {} {gate}",
                            entry.feature
                        ),
                    ),
                    &entry.feature,
                ),
            );
            break;
        }
    }
}

/// The run of one feature, judged by the delivery run gate.
pub(super) fn run_items(
    git: &impl Git,
    layout: &Layout,
    entry: &TreeEntry,
    feature: &Feature,
    sink: &mut Sink,
) {
    let plan_identity = PlanIdentity::read(&layout.plan_dir(&entry.feature).join("plan.md"))
        .ok()
        .flatten()
        .map(|identity| identity.fingerprint);
    let probes: Vec<DeliveryRepo> = feature
        .promotions
        .keys()
        .map(|repo| head_probe(git, layout, feature, repo))
        .collect();
    let run = evaluate_run(layout, &entry.feature, plan_identity.as_deref(), &probes);
    let observed = history(layout, &entry.feature)
        .ok()
        .and_then(|receipts| receipts.first().map(|r| r.updated_at.clone()));
    let feature_name = &entry.feature;
    let (code, state, owner, next) = match run.gate {
        RunGate::Absent | RunGate::Coherent => return,
        RunGate::Active => match entry.run.as_ref().map(|r| r.status) {
            Some(RunStatus::Blocked | RunStatus::Diverged) => (
                "attention.run_blocked",
                AttentionState::NeedsHuman,
                AttentionOwner::Human,
                format!(
                    "decide what the run needs, then continue it: ivar feature execute status {feature_name}"
                ),
            ),
            _ => (
                "attention.run_active",
                AttentionState::Running,
                AttentionOwner::Coordinator,
                format!(
                    "wait for the run, then finish it: ivar feature execute status {feature_name}"
                ),
            ),
        },
        RunGate::Failed => (
            "attention.run_failed",
            AttentionState::Failed,
            AttentionOwner::Coordinator,
            format!(
                "fix the cause, then start a new run: ivar feature execute start {feature_name}"
            ),
        ),
        RunGate::Stale => (
            "attention.run_stale",
            AttentionState::Review,
            AttentionOwner::Coordinator,
            format!(
                "run again for the current plan and heads: ivar feature execute start {feature_name}"
            ),
        ),
        RunGate::Unreadable => (
            "attention.run_unreadable",
            AttentionState::Unknown,
            AttentionOwner::Unknown,
            format!("repair the run record of `{feature_name}`: ivar doctor"),
        ),
    };
    sink.push(
        entry.depth,
        Finding::new((code, state, owner, next), feature_name).observed(observed.as_deref()),
    );
}

/// Only `run_gate` reads the repo and head of a probe, so every other field is
/// the most inert value.
pub(super) fn head_probe(
    git: &impl Git,
    layout: &Layout,
    feature: &Feature,
    repo: &RepoName,
) -> DeliveryRepo {
    DeliveryRepo {
        repo: repo.clone(),
        local_branch: feature.branch.clone(),
        source_sha: git
            .revision_commit(&layout.repo_bare(repo), feature.branch.as_str())
            .ok(),
        checks_fingerprint: String::new(),
        remote: String::new(),
        ref_prefix: None,
        push_refspec: String::new(),
        action: DeliveryAction::PushOnly,
        base_branch: feature.branch.clone(),
        dependencies: Vec::new(),
        blockers: Vec::new(),
        pending: Vec::new(),
        pr_url: None,
        default_branch: None,
        ff_possible: None,
        remote_default_tip: None,
        replaces_remote_tip: None,
        pr_title: None,
        pr_body: None,
        draft: None,
        merged_pr: None,
    }
}

/// A child's integration evidence. A root never has receipts to judge.
pub(super) fn integration_items(entry: &TreeEntry, sink: &mut Sink) {
    if entry.parent.is_none() {
        return;
    }
    let (code, state, owner, next) = match entry.state {
        FeatureIntegrationState::Failed => (
            "attention.integration_failed",
            AttentionState::Failed,
            AttentionOwner::Coordinator,
            format!(
                "fix the failing checks, then: ivar feature integrate {}",
                entry.feature
            ),
        ),
        FeatureIntegrationState::Stale => (
            "attention.integration_stale",
            AttentionState::NeedsHuman,
            AttentionOwner::Human,
            format!(
                "decide how to restore or redo the integration: ivar feature integrate {}",
                entry.feature
            ),
        ),
        _ => return,
    };
    sink.push(
        entry.depth,
        Finding::new((code, state, owner, next), &entry.feature),
    );
}

/// Open comments, counted only; no body is read into the output. Comments
/// that cannot be read are `unknown`.
pub(super) fn comment_items(layout: &Layout, entry: &TreeEntry, sink: &mut Sink) {
    let finding = match ReviewComments::read(layout, &entry.feature) {
        Err(_) => (
            "attention.comments_unreadable",
            AttentionState::Unknown,
            AttentionOwner::Unknown,
            format!(
                "repair the review comments of `{}`: ivar doctor",
                entry.feature
            ),
        ),
        Ok(comments) => {
            let open = comments
                .comments
                .iter()
                .filter(|c| c.status == CommentStatus::Open)
                .count();
            if open == 0 {
                return;
            }
            (
                "attention.comments_open",
                AttentionState::Review,
                AttentionOwner::Coordinator,
                format!(
                    "resolve {open} open comment(s): ivar review comment list {} --status open",
                    entry.feature
                ),
            )
        }
    };
    sink.push(entry.depth, Finding::new(finding, &entry.feature));
}
