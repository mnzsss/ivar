//! The run gate: what the root feature's most recent run says about delivering
//! it.
//!
//! The newest receipt comes from [`crate::store::feature::run::history`], not
//! `RunReceipt::read`: `finish` archives a terminal run and `run.json` is gone
//! by the time anyone delivers. Nothing here writes — a feature that never ran
//! gets an explicit `Absent`, not a receipt.
//!
//! | newest run | gate |
//! | -- | -- |
//! | none | `Absent` |
//! | active, blocked (paused), diverged | `Active` |
//! | failed, or succeeded with a self-contradicting report | `Failed` |
//! | succeeded, coherent, same plan and heads | `Coherent` |
//! | succeeded for another plan, head or participant; interrupted; legacy | `Stale` |
//! | unreadable, from a future version, naming another feature | `Unreadable` |
//!
//! Every reason is a stable sentence built from the id, status, plan link,
//! consistency and coverage only, because the preview fingerprint hashes them.

use super::super::pull_requests::branch_pull_requests;
use crate::domain::feature::{
    CheckpointKind, DeliveryAction, DeliveryRepo, DeliveryRun, DraftAction, RunGate, RunOutcome,
    RunProvenance, RunReceipt, RunStatus,
};
use crate::domain::name::FeatureName;
use crate::error::{Failure, FixAction};
use crate::store::feature::run::history;
use crate::store::layout::Layout;

/// Read the newest run of `root` and decide how it bears on delivery.
///
/// `plan_identity` is the plan's current fingerprint and `repos` the selected
/// repos with their branch tips. A read failure is a gate, not an error:
/// `Unreadable` is refused by the same blocker list as every other gate.
pub(crate) fn evaluate_run(
    layout: &Layout,
    root: &FeatureName,
    plan_identity: Option<&str>,
    repos: &[DeliveryRepo],
) -> DeliveryRun {
    let receipts = match history(layout, root) {
        Ok(receipts) => receipts,
        Err(failure) => {
            return DeliveryRun {
                id: None,
                gate: RunGate::Unreadable,
                reasons: vec![format!(
                    "the run history of `{root}` cannot be read ({})",
                    failure.code
                )],
            };
        }
    };
    let Some(receipt) = receipts.first() else {
        return DeliveryRun {
            id: None,
            gate: RunGate::Absent,
            reasons: vec![format!("`{root}` has no run")],
        };
    };
    let id = receipt.id.to_string();
    let (gate, reasons) = classify(receipt, root, plan_identity, repos);
    DeliveryRun {
        id: Some(id),
        gate,
        reasons,
    }
}

fn classify(
    receipt: &RunReceipt,
    root: &FeatureName,
    plan_identity: Option<&str>,
    repos: &[DeliveryRepo],
) -> (RunGate, Vec<String>) {
    let id = &receipt.id;
    if &receipt.feature != root {
        return (
            RunGate::Unreadable,
            vec![format!(
                "run {id} names feature `{}`, not `{root}`",
                receipt.feature
            )],
        );
    }
    match receipt.status {
        RunStatus::Active | RunStatus::Blocked | RunStatus::Diverged => (
            RunGate::Active,
            vec![format!(
                "run {id} is {}: finish it (`ivar feature execute finish`) before delivering",
                receipt.status
            )],
        ),
        RunStatus::Failed => (RunGate::Failed, vec![format!("run {id} failed")]),
        RunStatus::Interrupted => (
            RunGate::Stale,
            vec![format!(
                "run {id} was interrupted: there is no current proof"
            )],
        ),
        RunStatus::Succeeded => classify_succeeded(receipt, plan_identity, repos),
    }
}

fn classify_succeeded(
    receipt: &RunReceipt,
    plan_identity: Option<&str>,
    repos: &[DeliveryRepo],
) -> (RunGate, Vec<String>) {
    let id = &receipt.id;
    if receipt.provenance == RunProvenance::LegacyImport {
        return (
            RunGate::Stale,
            vec![format!(
                "run {id} was imported from a legacy board: there is no current proof"
            )],
        );
    }

    let report = receipt
        .checkpoints
        .iter()
        .rev()
        .find(|checkpoint| checkpoint.kind == CheckpointKind::Terminated)
        .and_then(|checkpoint| checkpoint.report.as_ref());
    let Some(report) = report else {
        return (
            RunGate::Failed,
            vec![format!("run {id} succeeded but recorded no report")],
        );
    };
    let contradictions = report.consistency(RunOutcome::Succeeded);
    if !contradictions.is_empty() {
        let codes = contradictions
            .iter()
            .map(|why| why.code())
            .collect::<Vec<_>>()
            .join(", ");
        return (
            RunGate::Failed,
            vec![format!(
                "run {id} succeeded but its report contradicts it ({codes})"
            )],
        );
    }

    let mut stale = Vec::new();
    if plan_identity != Some(receipt.plan_fingerprint.as_str()) {
        stale.push(format!(
            "run {id} was for another plan than the current one"
        ));
    }
    match &receipt.final_diff {
        None => stale.push(format!("run {id} recorded no revisions")),
        Some(diff) => {
            for repo in repos {
                match diff.repos.get(repo.repo.as_str()) {
                    None => stale.push(format!("{}: not a participant of run {id}", repo.repo)),
                    Some(seen) if repo.source_sha.as_deref() != Some(seen.head.as_str()) => {
                        stale.push(format!("{}: its head differs from run {id}'s", repo.repo));
                    }
                    Some(_) => {}
                }
            }
        }
    }
    if stale.is_empty() {
        (
            RunGate::Coherent,
            vec![format!("run {id} succeeded coherently")],
        )
    } else {
        (RunGate::Stale, stale)
    }
}

/// The diagnostic exception: after a failed run, delivery may only open
/// *new* pull requests as explicit drafts, in every selected repo. An existing
/// open PR (even one `--draft` would convert) disqualifies it, as does any
/// push-only repo or land mode, where no draft exists.
pub(crate) fn draft_diagnostic(repos: &[DeliveryRepo]) -> bool {
    !repos.is_empty()
        && repos.iter().all(|repo| {
            repo.action == DeliveryAction::NewPr && repo.draft == Some(DraftAction::CreateAsDraft)
        })
}

/// The blockers this run contributes to the preview and to apply.
pub(crate) fn blockers(run: &DeliveryRun, repos: &[DeliveryRepo]) -> Vec<String> {
    let reasons = run.reasons.join("; ");
    match run.gate {
        RunGate::Absent | RunGate::Stale | RunGate::Coherent => Vec::new(),
        RunGate::Active => vec![format!("the run gate is active: {reasons}")],
        RunGate::Unreadable => vec![format!("the run gate is unreadable: {reasons}")],
        RunGate::Failed if draft_diagnostic(repos) => Vec::new(),
        RunGate::Failed => vec![format!(
            "the run gate is failed: {reasons}; only a new draft pull request (`--draft`, no open PR) may deliver after a failed run"
        )],
    }
}

/// Before a diagnostic push, ask GitHub again: a pull request opened since the
/// preview would make this an edit of an existing PR, which the exception
/// never allows. A failed query refuses too.
pub(crate) fn recheck_no_open_pull_request(
    layout: &Layout,
    feature: &FeatureName,
    run: &DeliveryRun,
    repos: &[DeliveryRepo],
) -> Result<(), Failure> {
    if run.gate != RunGate::Failed {
        return Ok(());
    }
    // Only a new PR can deliver after a failed run, so only those repos can
    // have gained an open PR that matters; skip the network call for the rest.
    for repo in repos.iter().filter(|r| r.action == DeliveryAction::NewPr) {
        let bare = layout.repo_bare(&repo.repo);
        let observed = branch_pull_requests(&bare, repo.local_branch.as_str())?;
        if observed.open.is_some() {
            return Err(Failure::blocked(
                "deliver.run_open_pull_request",
                format!(
                    "`{}` has an open pull request, and the last run of `{feature}` failed",
                    repo.repo
                ),
            )
            .expected("no open pull request, so a failed run can only open a new draft")
            .actual(format!("`{}` already has an open pull request", repo.repo))
            .fix(FixAction::safe(
                "deliver.re_preview",
                format!(
                    "Fix the run (`ivar feature execute start`), or run `ivar feature deliver {feature} --preview` again."
                ),
            )));
        }
    }
    Ok(())
}
