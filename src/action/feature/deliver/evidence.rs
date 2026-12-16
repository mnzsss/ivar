//! Apply-time evidence check: the local facts the preview approved, read again
//! right before a write.
//!
//! Checks can run for minutes, and a commit made meanwhile would otherwise ship
//! without a new preview. Only stable local data is compared; remote-derived
//! pendings are not, because the batch's own pushes change them.

use crate::action::plan::identity::PlanIdentity;
use crate::domain::feature::{DeliveryPreview, DeliveryRepo};
use crate::error::{Failure, FixAction};
use crate::git::{self, Git};
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

use super::preview::plan_gate_state;
use crate::action::feature::verification;

/// Refuse with `deliver.evidence_changed` when the feature's local evidence no
/// longer matches `approved`: a repo's branch tip, its worktree's cleanliness
/// or branch, its checks, or the plan's identity and gate.
pub(crate) fn revalidate(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    approved: &DeliveryPreview,
) -> Result<(), Failure> {
    let mut changes = Vec::new();
    for repo in &approved.repos {
        changes.extend(repo_changes(git, layout, manifest, repo)?);
    }
    changes.extend(plan_changes(layout, approved)?);
    if changes.is_empty() {
        Ok(())
    } else {
        Err(evidence_changed(approved, &changes))
    }
}

/// What differs from the approved preview for one repo and the plan, each
/// change naming its repo. Lets a batch re-read only the repo about to be
/// written instead of the whole preview.
pub(crate) fn changes_for_repo(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    approved: &DeliveryPreview,
    repo: &DeliveryRepo,
) -> Result<Vec<String>, Failure> {
    let mut changes = repo_changes(git, layout, manifest, repo)?;
    changes.extend(plan_changes(layout, approved)?);
    Ok(changes)
}

fn repo_changes(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    repo: &DeliveryRepo,
) -> Result<Vec<String>, Failure> {
    let mut changes = Vec::new();
    let name = &repo.repo;
    let bare = layout.repo_bare(name);
    let worktree = layout.repo_worktree(name, &repo.local_branch);

    let tip = match git.revision_commit(&bare, &format!("refs/heads/{}", repo.local_branch)) {
        Ok(sha) => Some(sha),
        Err(git::Error::Refused { .. }) => None,
        Err(other) => return Err(other.into()),
    };
    if tip != repo.source_sha {
        changes.push(format!(
            "{name}: `{}` moved from {} to {}",
            repo.local_branch,
            repo.source_sha.as_deref().unwrap_or("-"),
            tip.as_deref().unwrap_or("-"),
        ));
    }
    match git.head_branch(&worktree) {
        Ok(branch) if branch == repo.local_branch.as_str() => {}
        Ok(branch) => changes.push(format!(
            "{name}: the worktree is on `{branch}`, not `{}`",
            repo.local_branch
        )),
        Err(error) => changes.push(format!(
            "{name}: the worktree's branch cannot be read: {error}"
        )),
    }
    match git.worktree_dirty(&worktree) {
        Ok(false) => {}
        Ok(true) => changes.push(format!("{name}: the worktree has uncommitted changes")),
        Err(error) => changes.push(format!(
            "{name}: the worktree's state cannot be read: {error}"
        )),
    }
    let checks = verification::fingerprint(&verification::checks_for(manifest, name))?;
    if checks != repo.checks_fingerprint {
        changes.push(format!("{name}: the configured checks changed"));
    }
    Ok(changes)
}

fn plan_changes(layout: &Layout, approved: &DeliveryPreview) -> Result<Vec<String>, Failure> {
    let mut changes = Vec::new();
    let identity = PlanIdentity::read(&layout.plan_dir(&approved.feature).join("plan.md"))?
        .map(|identity| identity.fingerprint);
    if identity != approved.plan_identity {
        changes.push("the plan changed".to_owned());
    }
    if plan_gate_state(layout, &approved.feature)? != approved.plan_gate {
        changes.push("the plan gate changed".to_owned());
    }
    Ok(changes)
}

/// The refusal for evidence that differs from the approved preview.
pub(crate) fn evidence_changed(approved: &DeliveryPreview, changes: &[String]) -> Failure {
    let feature = &approved.feature;
    Failure::blocked(
        "deliver.evidence_changed",
        format!("the evidence of `{feature}` changed since the approved preview"),
    )
    .expected("the revision, checks and plan the preview approved")
    .actual(changes.join("; "))
    .fix(FixAction::safe(
        "deliver.re_preview",
        format!(
            "Run `ivar feature deliver {feature} --preview` again, show it to the human, and apply with the new fingerprint."
        ),
    ))
}
