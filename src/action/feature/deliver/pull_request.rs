//! The pull request of one pushed repo: created, updated or left alone.

use crate::action::feature::pull_requests::{
    PullRequest, convert_pull_request_to_draft, create_pull_request, edit_pull_request, existing_pr,
};
use crate::domain::feature::{DeliveryAction, DraftAction};
use crate::domain::name::{FeatureName, RepoName};
use crate::error::{Failure, Warning};
use crate::git::Git;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

use super::outcome::PushResult;
use super::repos::base_failure;

#[allow(clippy::too_many_arguments)]
pub(super) fn create_pr_for_repo(
    git: &impl Git,
    manifest: &Manifest,
    layout: &Layout,
    feature_name: &FeatureName,
    repo: &crate::domain::feature::DeliveryRepo,
    pushes: &mut [PushResult],
    warnings: &mut Vec<Warning>,
) -> Option<(RepoName, Result<PullRequest, Failure>)> {
    if matches!(
        repo.action,
        DeliveryAction::PushOnly | DeliveryAction::LandOnDefault
    ) {
        return None;
    }
    if !pushes.iter().any(|push| push.repo == repo.repo && push.ok) {
        return None;
    }

    let bare = layout.repo_bare(&repo.repo);

    if let Some(failure) = base_failure(git, manifest, &bare, feature_name, repo) {
        warnings.push(Warning::new(
            failure.code,
            repo.repo.as_str(),
            failure.what.clone(),
        ));
        if let Some(push) = pushes.iter_mut().find(|push| push.repo == repo.repo) {
            push.detail = Some(match push.detail.take() {
                Some(earlier) => format!("no pull request: {}; {earlier}", failure.what),
                None => format!("no pull request: {}", failure.what),
            });
            push.fix = failure.fix_actions.first().cloned();
        }
        return None;
    }

    // The PR must describe what this batch pushed. A remote branch that no
    // longer sits at the approved revision (or cannot be read) belongs to
    // someone else's push: leave the PR alone and report it as pending.
    let remote_tip = git.remote_branch_tip(&bare, &repo.remote, repo.local_branch.as_str());
    if !matches!((&remote_tip, repo.source_sha.as_deref()), (Ok(Some(tip)), Some(sha)) if tip == sha)
    {
        let seen = match &remote_tip {
            Ok(Some(tip)) => format!("holds {tip}"),
            Ok(None) => "is gone".to_owned(),
            Err(error) => format!("could not be read: {error}"),
        };
        let what = format!(
            "the remote branch `{}` {seen}, not the pushed {}; no pull request was created or edited",
            repo.local_branch,
            repo.source_sha.as_deref().unwrap_or("-"),
        );
        warnings.push(Warning::new(
            "deliver.pr_remote_moved",
            repo.repo.as_str(),
            format!(
                "{what}. Run `ivar feature deliver {feature_name} --preview` again to review it"
            ),
        ));
        if let Some(push) = pushes.iter_mut().find(|push| push.repo == repo.repo) {
            push.detail = Some(match push.detail.take() {
                Some(earlier) => format!("{what}; {earlier}"),
                None => what,
            });
        }
        return None;
    }

    let (mut result, should_convert) = open_or_update_pr(git, &bare, feature_name, repo);

    // Convert only an existing PR. A planned conversion whose PR vanished
    // is recreated as draft above, so it needs no follow-up transition.
    if repo.draft == Some(DraftAction::ConvertToDraft)
        && should_convert
        && let Ok(pr) = &mut result
    {
        match convert_pull_request_to_draft(&bare, &pr.url) {
            Ok(()) => pr.is_draft = true,
            Err(failure) => warnings.push(Warning::new(
                "deliver.pr_draft_conversion_failed",
                repo.repo.as_str(),
                format!("{}: {}", failure.code, failure.what),
            )),
        }
    }

    Some((repo.repo.clone(), result))
}

/// Create or update the PR for a repo. A branch that already has a PR was
/// updated by the push above — `gh pr create` would only refuse it as a
/// duplicate. Its URL is still part of the report, and `gh pr list` is the
/// only place it comes from. The returned `bool` is `should_convert`.
fn open_or_update_pr(
    _git: &impl Git,
    bare: &camino::Utf8Path,
    feature_name: &FeatureName,
    repo: &crate::domain::feature::DeliveryRepo,
) -> (Result<PullRequest, Failure>, bool) {
    let want_draft = repo.draft.is_some();
    match repo.action {
        DeliveryAction::UpdatePr => match existing_pr(bare, repo.local_branch.as_str()) {
            Err(failure) => (Err(failure), false),
            Ok(None) => (
                create_pull_request(
                    bare,
                    &repo.local_branch,
                    &repo.base_branch,
                    feature_name,
                    repo.pr_title.as_deref(),
                    repo.pr_body.as_deref(),
                    want_draft,
                ),
                false,
            ),
            Ok(Some(pr)) => (
                edit_pull_request(
                    bare,
                    &pr.url,
                    repo.pr_title.as_deref(),
                    repo.pr_body.as_deref(),
                )
                .map(|_| pr),
                true,
            ),
        },
        DeliveryAction::NewPr => (
            create_pull_request(
                bare,
                &repo.local_branch,
                &repo.base_branch,
                feature_name,
                repo.pr_title.as_deref(),
                repo.pr_body.as_deref(),
                want_draft,
            ),
            false,
        ),
        DeliveryAction::PushOnly | DeliveryAction::LandOnDefault => unreachable!(),
    }
}
