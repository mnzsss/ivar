//! Non-land apply execution: ordered verification checks, best-effort branch push, PR creation and linking.

use std::collections::BTreeMap;

use crate::action::feature::pull_requests::{
    PullRequest, convert_pull_request_to_draft, create_pull_request, edit_pull_request,
    existing_pr, link_sibling_prs,
};
use crate::action::feature::verification;
use crate::action::memory::delivery::Emitter;
use crate::domain::feature::{DeliveryAction, DeliveryPreview, DraftAction, Feature};
use crate::domain::name::{FeatureName, RepoName};
use crate::error::{Failure, FixAction, Report, Warning};
use crate::git::Git;
use crate::infra::git_url::{carries_credentials, hide_credentials};
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

use super::events;
use super::evidence;
use super::outcome::{DeliverOutcome, PullRequestRef, PushResult, RepoCheckResult};
use super::repos::{base_failure, push_repo};

/// Execute non-land delivery apply: run root repo verification checks, push feature branches best-effort, and handle PRs.
#[cfg(test)]
pub(crate) fn execute(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    feature_name: &FeatureName,
    feature: &Feature,
    preview: DeliveryPreview,
) -> Result<Report<DeliverOutcome>, Failure> {
    execute_with(git, layout, manifest, feature_name, feature, preview, None)
}

/// [`execute`], recording each repo's `checks` and `pushed` events as that
/// repo is pushed and its `pr` event once the PR exists, so a later repo's
/// failure cannot lose what an earlier one already did.
pub(super) fn execute_with(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    feature_name: &FeatureName,
    feature: &Feature,
    mut preview: DeliveryPreview,
    emitter: Option<&Emitter<'_>>,
) -> Result<Report<DeliverOutcome>, Failure> {
    let mut pushes: Vec<PushResult> = Vec::new();
    let mut checks = Vec::new();
    let mut warnings = Vec::new();

    // -- Phase 1: run each root repo's ordered checks, then push best-effort --
    let interrupted = check_and_push_all(
        git,
        layout,
        manifest,
        feature,
        &preview,
        emitter,
        &mut Batch {
            pushes: &mut pushes,
            checks: &mut checks,
            warnings: &mut warnings,
        },
    )?;

    // -- Phase 2: create PRs for repos that need them -------------------------
    let mut pr_results: Vec<(RepoName, Result<PullRequest, Failure>)> = Vec::new();
    if !interrupted {
        for repo in &preview.repos {
            if let Some(entry) = create_pr_for_repo(
                git,
                manifest,
                layout,
                feature_name,
                repo,
                &mut pushes,
                &mut warnings,
            ) {
                pr_results.push(entry);
            }
        }
    }

    let mut pr_url_map: BTreeMap<RepoName, String> = BTreeMap::new();
    for (repo_name, result) in pr_results {
        match result {
            Ok(pr) => {
                if let Some(push) = pushes.iter_mut().find(|push| push.repo == repo_name) {
                    let pr_ref = PullRequestRef {
                        number: pr.number,
                        url: pr.url.clone(),
                        draft: pr.is_draft,
                    };
                    if let (Some(emitter), Some(delivery)) = (
                        emitter,
                        preview.repos.iter().find(|repo| repo.repo == repo_name),
                    ) {
                        events::emit_pr_opened(emitter, feature, delivery, &pr_ref);
                    }
                    push.pr = Some(pr_ref);
                }
                pr_url_map.insert(repo_name, pr.url);
            }
            Err(failure) => {
                warnings.push(Warning::new(
                    "deliver.pr_create_failed",
                    repo_name.as_str(),
                    failure.what,
                ));
            }
        }
    }

    // Record PR URLs on the preview repos so they round-trip through JSON.
    for repo in &mut preview.repos {
        if let Some(url) = pr_url_map.get(&repo.repo) {
            repo.pr_url = Some(url.clone());
        }
    }

    if !pr_url_map.is_empty()
        && let Err(failure) = remember_pull_requests(layout, feature_name, &pr_url_map)
    {
        warnings.push(Warning::new(
            "deliver.pr_url_not_saved",
            feature_name.as_str(),
            failure.what,
        ));
    }

    // -- Phase 3: link sibling PRs (second pass — URLs only known after phase 2)
    let pr_urls: Vec<String> = pr_url_map.into_values().collect();
    if !pr_urls.is_empty() && links_siblings(&preview, feature) {
        link_sibling_prs(&pr_urls);
    }

    Ok(Report::with_warnings(
        DeliverOutcome {
            root: layout.root().to_path_buf(),
            preview,
            blockers: Vec::new(),
            apply_command: None,
            pushes,
            land: Vec::new(),
            checks,
            contract_results: Vec::new(),
        },
        warnings,
    ))
}

/// What phase 1 accumulates.
struct Batch<'a> {
    pushes: &'a mut Vec<PushResult>,
    checks: &'a mut Vec<RepoCheckResult>,
    warnings: &'a mut Vec<Warning>,
}

/// Phase 1. A repo whose checks fail is not pushed — its work did not verify —
/// while the rest of the batch continues. Returns `true` when drifted evidence
/// stopped the batch after a write.
fn check_and_push_all(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    feature: &Feature,
    preview: &DeliveryPreview,
    emitter: Option<&Emitter<'_>>,
    batch: &mut Batch<'_>,
) -> Result<bool, Failure> {
    let feature_name = &feature.name;
    for repo in &preview.repos {
        let check_result = run_repo_checks(layout, manifest, feature, repo)?;
        // Checks take time: re-read this repo's evidence (and the plan's)
        // before its write. Before any write it refuses; after one it stops
        // the rest and keeps what was already pushed.
        if check_result.passed {
            let changes = evidence::changes_for_repo(git, layout, manifest, preview, repo)?;
            if !changes.is_empty() {
                if !batch.pushes.iter().any(|push| push.ok) {
                    return Err(evidence::evidence_changed(preview, &changes));
                }
                batch.warnings.push(Warning::new(
                    "deliver.evidence_changed",
                    repo.repo.as_str(),
                    format!(
                        "{}; `{}` and the repos after it were not pushed, and no pull request was opened or edited. Run `ivar feature deliver {feature_name} --preview` again and apply the new fingerprint",
                        changes.join("; "),
                        repo.repo,
                    ),
                ));
                batch.checks.push(check_result);
                return Ok(true);
            }
        }
        let mut repo_warnings = Vec::new();
        let push = if check_result.passed {
            let (push, push_warnings) = push_one(git, layout, feature, repo);
            repo_warnings.extend(push_warnings);
            push
        } else {
            repo_warnings.push(Warning::new(
                "deliver.checks_failed",
                repo.repo.as_str(),
                "root checks failed; this repo was not pushed",
            ));
            PushResult {
                repo: repo.repo.clone(),
                ok: false,
                detail: Some("root checks failed".to_owned()),
                pr: None,
                fix: None,
            }
        };
        if let Some(emitter) = emitter {
            events::emit_repo_pushed(emitter, feature, repo, &check_result, &push);
        }
        batch.pushes.push(push);
        batch.checks.push(check_result);
        batch.warnings.extend(repo_warnings);
    }
    Ok(false)
}

/// Stored on each promotion so `feature status` can later ask the forge
/// whether the delivery merged.
fn remember_pull_requests(
    layout: &Layout,
    feature_name: &FeatureName,
    pr_urls: &BTreeMap<RepoName, String>,
) -> Result<(), Failure> {
    Feature::update(layout, feature_name, |feature| {
        for (repo, url) in pr_urls {
            if let Some(promotion) = feature.promotions.get_mut(repo) {
                promotion.pr_url = Some(url.clone());
            }
        }
        Ok(())
    })
}

/// A partial delivery cannot see the PRs of the repos it did not select, so
/// it leaves the Sibling PRs comment of the full delivery intact.
pub(crate) fn links_siblings(preview: &DeliveryPreview, feature: &Feature) -> bool {
    preview.repos.len() == feature.promotions.len()
}

/// How a repo's branch reached the remote.
enum Pushed {
    /// An ordinary push: the remote's branch was an ancestor of ours.
    Plain,
    /// The remote's branch was replaced, with a lease on this tip — the one
    /// the last delivery recorded.
    Replaced(String),
}

/// Push the repo's branch. When the preview observed a remote tip this branch
/// does not contain, replace exactly that tip with a lease on it; otherwise
/// push plainly.
///
/// The approved fingerprint covers the tip (`replaces_remote_tip`), and apply
/// recomputes the preview first, so a remote that moved since is refused before
/// any push. A remote that moves in the instant after that makes the lease
/// fail, and the failure is returned for the recovery command.
fn push_or_replace(
    git: &impl Git,
    bare: &camino::Utf8Path,
    repo: &crate::domain::feature::DeliveryRepo,
) -> Result<Pushed, Failure> {
    let Some(tip) = repo.replaces_remote_tip.as_deref() else {
        return push_repo(git, bare, repo).map(|()| Pushed::Plain);
    };
    git.push_with_lease(
        bare,
        &repo.remote,
        repo.source_sha
            .as_deref()
            .unwrap_or_else(|| repo.local_branch.as_str()),
        &format!("refs/heads/{}", repo.local_branch),
        tip,
    )?;
    Ok(Pushed::Replaced(tip.to_owned()))
}

/// Stored on the promotion so a later delivery can tell the remote's tip is
/// ivar's own push. Written on the push, not on the PR: a branch pushed
/// whose PR then failed must still be recognised.
fn remember_delivered_sha(
    layout: &Layout,
    feature_name: &FeatureName,
    repo: &crate::domain::feature::DeliveryRepo,
    sha: &str,
) -> Result<(), Failure> {
    Feature::update(layout, feature_name, |feature| {
        if let Some(promotion) = feature.promotions.get_mut(&repo.repo) {
            promotion.delivered_sha = Some(sha.to_owned());
        }
        Ok(())
    })
}

fn run_repo_checks(
    layout: &Layout,
    manifest: &Manifest,
    feature: &Feature,
    repo: &crate::domain::feature::DeliveryRepo,
) -> Result<RepoCheckResult, Failure> {
    let worktree = layout.repo_worktree(&repo.repo, &feature.branch);
    let repo_checks = verification::checks_for(manifest, &repo.repo);
    let run = verification::run(&repo_checks, &worktree)?;
    let passed = run.results.iter().all(|result| result.success);
    Ok(RepoCheckResult {
        repo: repo.repo.clone(),
        passed,
        results: run.results,
    })
}

fn push_one(
    git: &impl Git,
    layout: &Layout,
    feature: &Feature,
    repo: &crate::domain::feature::DeliveryRepo,
) -> (PushResult, Vec<Warning>) {
    let mut warnings = Vec::new();
    let bare = layout.repo_bare(&repo.repo);
    // The approved revision is what the push sends, so it is what is recorded.
    let pushing = repo.source_sha.clone();
    let push = match push_or_replace(git, &bare, repo) {
        Ok(pushed) => {
            match &pushing {
                Some(sha) => {
                    if let Err(failure) = remember_delivered_sha(layout, &feature.name, repo, sha) {
                        warnings.push(Warning::new(
                            "deliver.delivered_sha_not_saved",
                            repo.repo.as_str(),
                            failure.what,
                        ));
                    }
                }
                None => warnings.push(Warning::new(
                    "deliver.delivered_sha_not_saved",
                    repo.repo.as_str(),
                    "the pushed tip could not be read, so a later delivery cannot recognise this push",
                )),
            }
            PushResult {
                repo: repo.repo.clone(),
                ok: true,
                detail: match pushed {
                    Pushed::Plain => None,
                    Pushed::Replaced(sha) => Some(format!(
                        "force-pushed with lease: replaced `{}` at {sha}, the tip the preview showed",
                        repo.remote_branch(repo.local_branch.as_str()),
                    )),
                },
                pr: None,
                fix: None,
            }
        }
        Err(failure) => {
            let (detail, fix) =
                if rejected_as_non_fast_forward(&failure) || rejected_lease(&failure) {
                    (
                        "push rejected: the remote branch carries commits this branch does not"
                            .to_owned(),
                        Some(force_with_lease_fix(git, &bare, repo)),
                    )
                } else {
                    (failure.what, None)
                };
            warnings.push(Warning::new(
                "deliver.push_failed",
                repo.repo.as_str(),
                detail.clone(),
            ));
            PushResult {
                repo: repo.repo.clone(),
                ok: false,
                detail: Some(detail),
                pr: None,
                fix,
            }
        }
    };
    (push, warnings)
}

#[allow(clippy::too_many_arguments)]
fn create_pr_for_repo(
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

/// Whether git refused the push because the remote branch has moved on.
///
/// Matched on git's own wording: there is no exit code or porcelain that says
/// this, and the sentence is what an operator would otherwise have to read.
/// A `--force-with-lease` push refused because the remote tip is not the one
/// the lease named.
fn rejected_lease(failure: &Failure) -> bool {
    let text = failure.actual.as_deref().unwrap_or(&failure.what);
    text.contains("stale info") || text.contains("force-with-lease")
}

fn rejected_as_non_fast_forward(failure: &Failure) -> bool {
    let text = failure.actual.as_deref().unwrap_or(&failure.what);
    text.contains("non-fast-forward")
        || text.contains("fetch first")
        || text.contains("Updates were rejected")
}

/// The recovery for a rejected push, as a command a human runs themselves.
///
/// ivar force-pushes on its own only over the tip the approved preview named
/// (see [`push_or_replace`]). A remote that moved since is work the human has
/// not seen, so replacing it stays a human's decision.
fn force_with_lease_fix(
    git: &impl Git,
    bare: &camino::Utf8Path,
    repo: &crate::domain::feature::DeliveryRepo,
) -> FixAction {
    let branch = repo.local_branch.as_str();
    let remote_branch = repo.remote_branch(branch);
    // Unprefixed: the short name, exactly as before. Prefixed: the full ref,
    // so the lease guards the same ref the push replaces.
    let lease_ref = if repo.ref_prefix.is_some() {
        format!("refs/heads/{remote_branch}")
    } else {
        branch.to_owned()
    };
    let lease = git
        .remote_branch_tip(bare, &repo.remote, branch)
        .ok()
        .flatten()
        .map_or_else(
            || format!("--force-with-lease={lease_ref}"),
            |tip| format!("--force-with-lease={lease_ref}:{tip}"),
        );
    // The clone's `origin` is the same address, so a command that must not show
    // the credential can still run.
    let remote = if carries_credentials(&repo.remote) {
        "origin"
    } else {
        &repo.remote
    };
    FixAction::unsafe_(
        "deliver.force_with_lease",
        format!(
            "Review what `{}` already holds on `{remote_branch}` — this replaces it. Then push it by hand.",
            hide_credentials(&repo.remote)
        ),
    )
    .command(format!(
        "git --git-dir {bare} push {lease} {remote} {branch}:refs/heads/{remote_branch}",
    ))
}
