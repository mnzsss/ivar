//! The repo half of delivery: building each promoted repo's `DeliveryRepo`
//! preview entry, pushing the feature branch, and the dependency ordering that
//! makes the push order (and therefore the fingerprint) well-defined.

use std::collections::BTreeMap;

use camino::Utf8Path;

use crate::action::feature::deliver::input::PullRequestMetadata;
use crate::action::feature::verification;
use crate::domain::feature::Feature;
use crate::domain::feature::{DeliveryAction, DeliveryMode, DeliveryRepo, DraftAction, MergedPr};
use crate::domain::name::{FeatureName, RepoName};
use crate::error::{Failure, FixAction};
use crate::git::{self, TargetState};
use crate::store::layout::Layout;
use crate::store::manifest::{Manifest, Repo};

use super::super::base;
use super::super::pull_requests::{BranchPullRequests, branch_pull_requests};

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_repos(
    git: &impl git::Git,
    layout: &Layout,
    manifest: &Manifest,
    feature: &Feature,
    mode: DeliveryMode,
    resolved_metadata: &std::collections::BTreeMap<RepoName, PullRequestMetadata>,
    selection: &std::collections::BTreeSet<RepoName>,
) -> Result<Vec<DeliveryRepo>, Failure> {
    feature
        .promotions
        .iter()
        .filter(|(repo_name, _)| selection.contains(*repo_name))
        .map(|(repo_name, promotion)| {
            build_repo_entry(
                git,
                layout,
                manifest,
                feature,
                mode,
                resolved_metadata,
                repo_name,
                promotion,
            )
        })
        .collect()
}

/// Whether work is unpushed is a fact about the remote, so it is asked of
/// the remote. Every local stand-in for it is wrong here: `deliver` pushes
/// to the manifest URL rather than to a named remote, so git records
/// neither an upstream nor a remote-tracking ref for a push ivar made — and
/// a branch ivar created and delivered, which is the ordinary shape of a new
/// feature, would read as unpushed forever.
///
/// `ls-remote` is a read, so the preview stays side-effect-free, which is
/// the property that matters; it already reaches the network for the PR
/// action just below.
fn push_readiness(
    git: &impl git::Git,
    bare: &Utf8Path,
    worktree: &Utf8Path,
    feature: &Feature,
    declared: &Repo,
    promotion: &crate::domain::feature::Promotion,
    mode: DeliveryMode,
) -> Result<PushReadiness, Failure> {
    let mut blockers = Vec::new();
    let mut pending = Vec::new();
    let mut replaces = None;
    // Only a push-mode delivery pushes the feature branch itself, so only it
    // may replace the branch's remote tip.
    let replaceable = mode == DeliveryMode::Push;
    let delivered = promotion.delivered_sha.as_deref();

    let branch_exists = git
        .list_branches(bare)?
        .iter()
        .any(|branch| branch == feature.branch.as_str());
    if !branch_exists {
        blockers.push("branch not materialised; promote the repo first".to_owned());
    }

    if branch_exists {
        let base = base::fresh_base_ref(git, bare, declared.default_branch().as_str());
        let ahead = git.commits_ahead(bare, &base, feature.branch.as_str())?;
        if ahead > 0 {
            match git.remote_branch_tip(bare, declared.url(), feature.branch.as_str()) {
                // Only what the remote does not carry is pending. Its tip
                // is unreadable here when the remote moved on without us,
                // and then everything beyond the base is the honest count.
                Ok(Some(tip)) => {
                    let unpushed = git
                        .commits_ahead(bare, &tip, feature.branch.as_str())
                        .unwrap_or(ahead);
                    if unpushed > 0 {
                        pending.push(format!("{unpushed} commit(s) not pushed"));
                    }
                    // The remote holds a tip this branch does not contain (a
                    // rebase, or a commit pushed by another tool): apply
                    // replaces it, with a lease on exactly that tip. Said
                    // here so the approval of the fingerprint is the approval
                    // of the force-push.
                    let contained = if replaceable {
                        match git.is_ancestor(bare, &tip, feature.branch.as_str()) {
                            Ok(answer) => Some(answer),
                            // A tip absent from the bare clone cannot be in
                            // this branch's history: that is "not an
                            // ancestor", and the preview names the sha for
                            // approval. Any other error is "unknown".
                            Err(_) if git.revision_commit(bare, &tip).is_err() => Some(false),
                            Err(_) => None,
                        }
                    } else {
                        Some(true)
                    };
                    if contained.is_none() {
                        // The tip was never inspected locally (not fetched),
                        // so it is not ours to announce a force-push over.
                        // Fixed wording: this text is part of the fingerprint.
                        pending.push(format!(
                            "remote commit {tip} could not be compared with this branch; it will not be replaced"
                        ));
                    } else if contained == Some(false) {
                        let since = if delivered == Some(tip.as_str()) {
                            " since the last delivery"
                        } else {
                            ""
                        };
                        pending.push(format!(
                            "replaces remote commit {tip}{since}; will be pushed with --force-with-lease over {tip}"
                        ));
                        replaces = Some(tip);
                    }
                }
                Ok(None) => pending.push(format!("{ahead} commit(s) not pushed")),
                // What the remote holds is unknown, so the doubt is the
                // report. git's own sentence is left out on purpose: this
                // text is part of the fingerprint apply is gated on, and
                // must not vary with the wording of a network error.
                Err(_) => pending.push(format!(
                    "{ahead} commit(s) of unconfirmed delivery — the remote did not answer"
                )),
            }
        }
    }

    let worktree_present = matches!(
        git.target_state(worktree).unwrap_or(TargetState::Absent),
        TargetState::Repository
    );
    if worktree_present && git.worktree_dirty(worktree)? {
        blockers.push("worktree has uncommitted changes".to_owned());
    }

    Ok(PushReadiness {
        blockers,
        pending,
        replaces_remote_tip: replaces,
    })
}

/// What the push-readiness check found for one repo.
struct PushReadiness {
    blockers: Vec<String>,
    pending: Vec<String>,
    replaces_remote_tip: Option<String>,
}

type LandModeChecks = (
    Option<crate::domain::name::BranchName>,
    Option<bool>,
    Option<String>,
);

#[allow(clippy::too_many_arguments)]
fn land_mode_checks(
    git: &impl git::Git,
    layout: &Layout,
    manifest: &Manifest,
    feature: &Feature,
    repo_name: &RepoName,
    bare: &Utf8Path,
    declared: &Repo,
    blockers: &mut Vec<String>,
) -> Result<LandModeChecks, Failure> {
    let default_branch = manifest
        .repos()
        .iter()
        .find(|repo| repo.name() == repo_name)
        .map(|repo| repo.default_branch().clone());

    let ff_possible = match &default_branch {
        Some(target) => {
            let default_wt = layout.repo_worktree(repo_name, target);
            if git.is_rebase_in_progress(&default_wt).unwrap_or(false) {
                blockers.push(format!("a rebase is in progress in `{default_wt}`"));
            }
            if git.worktree_dirty(&default_wt).unwrap_or(false) {
                blockers.push(format!(
                    "the default worktree at `{default_wt}` has uncommitted changes"
                ));
            }
            let is_ff = git.is_ancestor(bare, target.as_str(), feature.branch.as_str())?;
            if !is_ff {
                blockers.push(format!(
                    "default branch `{target}` in repo `{repo_name}` cannot fast-forward to feature `{}`",
                    feature.name
                ));
            }
            Some(is_ff)
        }
        None => {
            blockers.push(format!(
                "default branch in repo `{repo_name}` is not declared in ivar.json"
            ));
            Some(false)
        }
    };

    let remote_default_tip = match &default_branch {
        Some(target) => git
            .remote_branch_tip(bare, declared.url(), target.as_str())
            .ok()
            .flatten(),
        None => None,
    };

    Ok((default_branch, ff_possible, remote_default_tip))
}

fn resolve_declared_repo<'a>(
    manifest: &'a Manifest,
    feature: &Feature,
    repo_name: &RepoName,
) -> Result<&'a Repo, Failure> {
    manifest
        .repos()
        .iter()
        .find(|repo| repo.name() == repo_name)
        .ok_or_else(|| {
            Failure::blocked(
                "deliver.repo_not_in_manifest",
                format!(
                    "`{repo_name}` is promoted into `{}` but is no longer in ivar.json",
                    feature.name
                ),
            )
            .expected("every promoted repo to still be declared in ivar.json")
            .actual(format!("`{repo_name}` does not appear in `repos`"))
            .fix(FixAction::safe(
                "deliver.restore_manifest",
                "Restore the repo to ivar.json (or demote it from the feature) before delivering.",
            ))
        })
}

fn ensure_repo_cloned_for_delivery(
    git: &impl git::Git,
    bare: &Utf8Path,
    repo_name: &RepoName,
) -> Result<(), Failure> {
    match git.target_state(bare)? {
        TargetState::Repository => Ok(()),
        TargetState::Occupied | TargetState::Absent => Err(Failure::blocked(
            "repo.bare_not_cloned",
            format!("`{repo_name}` has no bare clone yet"),
        )
        .expected("the repo to have been cloned by `ivar sync`")
        .actual(format!("`{bare}` does not exist"))
        .fix(FixAction::safe(
            "repo.sync_first",
            "Run `ivar sync` to clone the repo, then deliver again.",
        ))),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_repo_entry(
    git: &impl git::Git,
    layout: &Layout,
    manifest: &Manifest,
    feature: &Feature,
    mode: DeliveryMode,
    resolved_metadata: &std::collections::BTreeMap<RepoName, PullRequestMetadata>,
    repo_name: &RepoName,
    promotion: &crate::domain::feature::Promotion,
) -> Result<DeliveryRepo, Failure> {
    let declared = resolve_declared_repo(manifest, feature, repo_name)?;

    let bare = layout.repo_bare(repo_name);
    let worktree = layout.repo_worktree(repo_name, &feature.branch);
    ensure_repo_cloned_for_delivery(git, &bare, repo_name)?;

    let PushReadiness {
        mut blockers,
        pending,
        replaces_remote_tip,
    } = push_readiness(git, &bare, &worktree, feature, declared, promotion, mode)?;

    let observed = observe_pull_requests(mode, declared, &bare, feature)?;
    let existing = observed.as_ref().and_then(|seen| seen.open.as_ref());

    // A branch that carries the head of a merged PR and has no open PR would
    // be delivered as a second PR re-sending what the merge already landed.
    let merged_pr = already_merged(git, &bare, feature, observed.as_ref())?;
    if let Some(merged) = &merged_pr {
        blockers.push(merged.blocker(&feature.branch, declared.default_branch()));
    }

    let action = match mode {
        DeliveryMode::Push => {
            if !opens_pull_requests(declared) {
                DeliveryAction::PushOnly
            } else if existing.is_some() {
                DeliveryAction::UpdatePr
            } else {
                DeliveryAction::NewPr
            }
        }
        DeliveryMode::Land => DeliveryAction::LandOnDefault,
    };

    let (default_branch, ff_possible, remote_default_tip) = if mode == DeliveryMode::Land {
        land_mode_checks(
            git,
            layout,
            manifest,
            feature,
            repo_name,
            &bare,
            declared,
            &mut blockers,
        )?
    } else {
        (None, None, None)
    };

    let metadata = resolved_metadata
        .get(repo_name)
        .cloned()
        .unwrap_or_default();

    let source_sha = source_sha(git, &bare, feature)?;
    let checks_fingerprint =
        verification::fingerprint(&verification::checks_for(manifest, repo_name))?;
    let draft_action = draft_action(metadata.draft, mode, declared, existing);

    let mut repo = DeliveryRepo {
        repo: repo_name.clone(),
        local_branch: feature.branch.clone(),
        source_sha,
        checks_fingerprint,
        remote: declared.url().to_owned(),
        ref_prefix: declared.ref_prefix().map(str::to_owned),
        push_refspec: String::new(),
        action,
        base_branch: base::resolve(feature, promotion, declared.default_branch()),
        dependencies: Vec::new(),
        blockers,
        pending,
        pr_url: None,
        default_branch,
        ff_possible,
        remote_default_tip,
        replaces_remote_tip,
        pr_title: metadata.title,
        pr_body: metadata.body,
        draft: draft_action,
        merged_pr,
    };
    repo.push_refspec = format!(
        "{}:refs/heads/{}",
        repo.local_branch,
        repo.remote_branch(repo.local_branch.as_str())
    );

    // A base that no longer supports the PR is found here, before anything is
    // pushed: found at apply, the branch would already be published with no PR
    // to show for it. Apply keeps its own check for the window between the
    // preview and itself. Without the branch there is nothing to compare, and
    // "branch not materialised" has said so already.
    if matches!(
        repo.action,
        DeliveryAction::NewPr | DeliveryAction::UpdatePr
    ) && repo.source_sha.is_some()
        && let Some(failure) = base_failure(git, manifest, &bare, &feature.name, &repo)
    {
        repo.blockers.push(match failure.fix_actions.first() {
            Some(fix) => format!("{} — {}", failure.what, fix.what),
            None => failure.what,
        });
    }
    Ok(repo)
}

/// What the `--draft` intent means for this repo, derived from the single PR
/// observation so the baseline action and this decision can never disagree.
fn draft_action(
    intent: Option<bool>,
    mode: DeliveryMode,
    declared: &Repo,
    existing: Option<&crate::action::feature::pull_requests::PullRequest>,
) -> Option<DraftAction> {
    let draft = intent?;
    if !draft {
        return None;
    }
    if mode == DeliveryMode::Land || !opens_pull_requests(declared) {
        return None;
    }
    match existing {
        Some(pr) if pr.is_draft => None,              // already draft: no-op
        Some(_) => Some(DraftAction::ConvertToDraft), // ready -> draft
        None => Some(DraftAction::CreateAsDraft),     // new PR
    }
}

/// The full SHA `refs/heads/<branch>` points at in `bare`, or `None` when the
/// branch was never materialised.
fn source_sha(
    git: &impl git::Git,
    bare: &Utf8Path,
    feature: &Feature,
) -> Result<Option<String>, Failure> {
    // One `rev-parse` of the full ref: no listing of every branch, and no
    // window between "exists" and "resolve". Only git's refusal (the ref is not
    // there) means "never materialised"; an unopenable repo stays an error.
    // `revparse_single` resolves a full `refs/heads/...` name exactly as it
    // does a short one.
    let revision = format!("refs/heads/{}", feature.branch);
    match git.revision_commit(bare, &revision) {
        Ok(sha) => Ok(Some(sha)),
        Err(git::Error::Refused { .. }) => Ok(None),
        Err(other) => Err(other.into()),
    }
}

/// Predict the delivery action's input: only GitHub remotes get a PR. A repo
/// on any other host (a local path, a mirror, GitLab) is push-only — `gh`
/// cannot raise a PR there. For GitHub, check the remote: if an open PR
/// already exists for this branch we update it, otherwise we create one. In
/// land mode, the action is landing onto default.
///
/// The observation is made once — every state, so a PR that already merged is
/// seen too — and shared with the draft decision. Two separate `gh pr list`
/// calls would leave a window in which a PR opened between them yields
/// `NewPr` paired with `ConvertToDraft` — and apply would then create a second
/// PR. A non-GitHub remote or land mode observes nothing and calls no `gh`.
fn observe_pull_requests(
    mode: DeliveryMode,
    declared: &Repo,
    bare: &Utf8Path,
    feature: &Feature,
) -> Result<Option<BranchPullRequests>, Failure> {
    if mode == DeliveryMode::Push && opens_pull_requests(declared) {
        branch_pull_requests(bare, feature.branch.as_str()).map(Some)
    } else {
        Ok(None)
    }
}

/// The merged PR this branch still carries the head of, if any — the newest
/// such PR.
///
/// A merged PR for the branch *name* is not enough: a name reused after the
/// merge, cut fresh from the default branch, still has the old PR on record.
/// What marks the branch as already delivered is the PR's head being in the
/// branch's history. When that cannot be shown either way — the head object is
/// not in the bare clone, or the record carries none — the proof that the
/// branch is new is missing, so it counts as carrying it.
fn already_merged(
    git: &impl git::Git,
    bare: &Utf8Path,
    feature: &Feature,
    observed: Option<&BranchPullRequests>,
) -> Result<Option<MergedPr>, Failure> {
    // An open PR is the one to update, and nothing observed means no `gh` ran.
    let Some(seen) = observed.filter(|seen| seen.open.is_none()) else {
        return Ok(None);
    };
    if seen.merged.is_empty()
        || !git
            .list_branches(bare)?
            .iter()
            .any(|branch| branch == feature.branch.as_str())
    {
        return Ok(None);
    }
    Ok(seen
        .merged
        .iter()
        .find(|pr| {
            pr.head_oid.as_deref().is_none_or(|head| {
                git.is_ancestor(bare, head, feature.branch.as_str())
                    .unwrap_or(true)
            })
        })
        .map(|pr| MergedPr {
            number: pr.number,
            merge_commit: pr.merge_commit.clone().filter(|sha| !sha.is_empty()),
        }))
}

/// Whether the base still supports delivering onto it — a base gone from the
/// remote, or one this branch has drifted off of, would make a PR's diff
/// wrong. `None` means the check passed, or there was nothing to check.
///
/// The one place the facts are gathered, so the preview that refuses and the
/// apply that re-checks cannot disagree about what a base is.
pub(super) fn base_failure(
    git: &impl git::Git,
    manifest: &Manifest,
    bare: &Utf8Path,
    feature_name: &FeatureName,
    repo: &DeliveryRepo,
) -> Option<Failure> {
    let default_branch = manifest
        .repos()
        .iter()
        .find(|manifest_repo| manifest_repo.name() == &repo.repo)
        .map(|manifest_repo| manifest_repo.default_branch().clone())?;

    let remote_tip = git
        .remote_branch_tip(bare, &repo.remote, repo.base_branch.as_str())
        .map_err(|_| ());
    let secondary = match &remote_tip {
        // Ignored by `check_base` when the remote did not answer —
        // no point spending a local read on it.
        Err(()) => Ok(false),
        Ok(None) => git
            .is_ancestor(bare, repo.base_branch.as_str(), default_branch.as_str())
            .map_err(|_| ()),
        // Against the remote's own tip, not the local branch name:
        // `ivar sync` never re-fetches a non-default branch, so a
        // local `base_branch` ref can be stale — still an ancestor
        // of the local branch even though the remote has moved on.
        // A tip this bare clone never fetched is itself the answer
        // (`is_ancestor` refuses, `check_base` reads that as moved).
        Ok(Some(tip)) => git
            .is_ancestor(bare, tip, repo.local_branch.as_str())
            .map_err(|_| ()),
    };
    repo.check_base(feature_name, &remote_tip, secondary, &default_branch)
}

pub(crate) fn push_repo(
    git: &impl git::Git,
    bare: &Utf8Path,
    repo: &DeliveryRepo,
) -> Result<(), Failure> {
    let branch_exists = git
        .list_branches(bare)?
        .iter()
        .any(|branch| branch == repo.local_branch.as_str());
    if !branch_exists {
        return Err(Failure::blocked(
            "deliver.branch_not_materialised",
            format!(
                "`{}` has no `{}` branch to push",
                repo.repo, repo.local_branch
            ),
        )
        .expected("the feature branch to exist in the repo's bare clone")
        .actual("the branch is not there")
        .fix(FixAction::safe(
            "deliver.promote_first",
            format!(
                "Promote `{}` into the feature first, then deliver again.",
                repo.repo
            ),
        )));
    }

    // The approved revision, not the branch name: a commit made after the
    // preview is never sent.
    let from = repo
        .source_sha
        .as_deref()
        .unwrap_or_else(|| repo.local_branch.as_str());
    git.push(
        bare,
        &repo.remote,
        from,
        &format!("refs/heads/{}", repo.local_branch),
    )?;
    Ok(())
}

pub(crate) fn order_by_dependencies(repos: &mut Vec<DeliveryRepo>) {
    let mut remaining: BTreeMap<RepoName, usize> = repos
        .iter()
        .map(|repo| (repo.repo.clone(), repo.dependencies.len()))
        .collect();
    let mut ordered = Vec::with_capacity(repos.len());

    while !repos.is_empty() {
        let index = repos.iter().position(|repo| {
            repo.dependencies
                .iter()
                .all(|dep| !remaining.contains_key(dep))
        });
        let Some(index) = index else {
            ordered.append(repos);
            break;
        };
        let repo = repos.remove(index);
        remaining.remove(&repo.repo);
        ordered.push(repo);
    }

    *repos = ordered;
}

pub(super) fn opens_pull_requests(repo: &Repo) -> bool {
    repo.ref_prefix().is_none() && crate::infra::github::is_github_https(repo.url())
}
