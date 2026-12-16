use crate::action::memory::delivery::Emitter;
use crate::domain::delivery_event::{DeliveryEvent, DeliveryScope};
use crate::domain::feature::{DeliveryAction, DeliveryRepo, DraftAction, Feature};
use crate::domain::name::FeatureName;
use crate::error::Failure;
use crate::store::layout::Layout;

use super::outcome::{LandResult, PullRequestRef, PushResult, RepoCheckResult};

fn pr_action(repo: &DeliveryRepo) -> &'static str {
    match (repo.action, repo.draft) {
        (_, Some(DraftAction::ConvertToDraft)) => "convert-to-draft",
        (DeliveryAction::NewPr, _) => "new",
        _ => "update",
    }
}

/// The scope of a repo's events: the revision the preview approved, which is
/// the one verified and sent, not whatever the worktree holds by now.
fn repo_scope(feature: &Feature, repo: &DeliveryRepo) -> DeliveryScope {
    DeliveryScope::for_repo(
        feature,
        repo.repo.as_str(),
        repo.source_sha.as_deref().unwrap_or_default(),
    )
}

pub(super) fn emit_refused(
    emitter: &Emitter<'_>,
    layout: &Layout,
    feature: &str,
    presented_fingerprint: Option<&str>,
    failure: &Failure,
) {
    let Ok(name) = FeatureName::new(feature) else {
        return;
    };
    let Ok(Some(feature)) = Feature::read(layout, &name) else {
        return;
    };
    emitter.emit(
        DeliveryScope::for_feature(&feature),
        DeliveryEvent::Refused {
            code: failure.code.to_owned(),
            blockers: vec![failure.what.clone()],
            fingerprint: presented_fingerprint.unwrap_or_default().to_owned(),
        },
    );
}

pub(super) fn emit_plan_skipped(emitter: &Emitter<'_>, feature: &Feature, reason: &str) {
    emitter.emit(
        DeliveryScope::for_feature(feature),
        DeliveryEvent::PlanSkipped {
            reason: reason.to_owned(),
        },
    );
}

pub(super) fn emit_checks(emitter: &Emitter<'_>, scope: DeliveryScope, check: &RepoCheckResult) {
    let failed = check
        .results
        .iter()
        .filter(|result| !result.success)
        .map(|result| result.command.clone())
        .collect();
    emitter.emit(
        scope,
        DeliveryEvent::Checks {
            passed: check.passed,
            failed,
        },
    );
}

pub(super) fn emit_repo_pushed(
    emitter: &Emitter<'_>,
    feature: &Feature,
    repo: &DeliveryRepo,
    check: &RepoCheckResult,
    push: &PushResult,
) {
    let scope = repo_scope(feature, repo);
    emit_checks(emitter, scope.clone(), check);
    emitter.emit(
        scope,
        DeliveryEvent::Pushed {
            ok: push.ok,
            detail: push.detail.clone(),
            base: repo.base_branch.to_string(),
        },
    );
}

pub(super) fn emit_pr_opened(
    emitter: &Emitter<'_>,
    feature: &Feature,
    repo: &DeliveryRepo,
    pr: &PullRequestRef,
) {
    emitter.emit(
        repo_scope(feature, repo),
        DeliveryEvent::Pr {
            action: pr_action(repo).into(),
            number: pr.number,
            url: pr.url.clone(),
            draft: pr.draft,
        },
    );
}

pub(super) fn emit_land_outcome(
    emitter: &Emitter<'_>,
    feature: &Feature,
    repos: &[DeliveryRepo],
    land: &[LandResult],
) {
    for result in land {
        let repo = repos.iter().find(|repo| repo.repo == result.repo);
        debug_assert!(repo.is_some(), "land result for a repo outside the preview");
        let scope = repo.map_or_else(
            || DeliveryScope::for_repo(feature, result.repo.as_str(), ""),
            |repo| repo_scope(feature, repo),
        );
        emitter.emit(
            scope,
            DeliveryEvent::Landed {
                merged: result.merged,
                pushed: result.pushed,
                detail: result.detail.clone(),
            },
        );
    }
}
