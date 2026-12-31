//! `ivar repo remove` — deregister a repo from the hall.
//!
//! The inverse of `ivar repo add` (valhalla's **Deregister**): drops the repo
//! from `ivar.json` and tears down its entire `.ivar/repos/<name>/` tree — the
//! bare clone and every worktree, including the feature-branch worktrees of
//! any feature that promoted the repo — and purges the repo from the code
//! graph.
//!
//! Because that can destroy unpushed feature work, it is **gated**: it refuses
//! while the repo is promoted in any feature or referenced by any live session
//! (a session whose view dir exists), naming the blockers. `--force` lifts both
//! gates and cascades — removing the worktrees, scrubbing the repo from every
//! feature's promotion records, regenerating each provider's config, and
//! repairing the dangling `repos/<name>` symlink in every live view dir.
//!
//! Teardown is best-effort per step: a step that fails becomes a
//! [`Warning`] and the run continues. The manifest write and provider
//! regeneration are the authoritative final steps, so an interrupted run
//! leaves state that a retry — idempotent, because absent targets are
//! skipped — can finish.

use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use crate::domain::feature::Feature;
#[cfg(test)]
use crate::domain::name::FeatureName;
use crate::domain::name::RepoName;
use crate::error::{Failure, FixAction, Outcome, Report, Warning, WriteHuman};
use crate::git::{self, Git};
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

use super::super::sync::{self, Change, Entry};
use super::super::{discover_hall, read_manifest};
use super::teardown::{
    features_promoting, forget_repo_in_graph, live_view_dirs, record_step, remove_repo_dir,
    repair_view_dir_symlinks, view_dir_references,
};
use crate::action::Ctx;

const STEP_FAILED: &str = "repo.remove_step_failed";

/// What `ivar repo remove` needs.
#[derive(Debug, Clone)]
pub struct RemoveInput {
    /// The repo's name, unvalidated — [`RepoName`] is this module's job.
    pub name: String,
    /// Lift the promotion and live-session gates and cascade the teardown.
    pub force: bool,
}

/// What `ivar repo remove` did.
#[derive(Debug, Clone, Serialize)]
pub struct RemoveOutcome {
    /// The hall root this ran against.
    pub root: Utf8PathBuf,
    /// The repo, as it was removed from `ivar.json`.
    pub name: RepoName,
    /// Every teardown step, in the order it ran. A step ending in
    /// [`Change::Failed`] also produced a warning — the run continued.
    pub steps: Vec<Entry>,
}

impl WriteHuman for RemoveOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(w, "Removed repo `{}` from {}", self.name, self.root)?;
        if self.steps.is_empty() {
            writeln!(w, "  (nothing to tear down)")?;
        }
        for step in &self.steps {
            match &step.detail {
                Some(detail) => {
                    writeln!(w, "  {} {} — {detail}", step.change.symbol(), step.label)?
                }
                None => writeln!(w, "  {} {}", step.change.symbol(), step.label)?,
            }
        }
        Ok(())
    }
}

/// Remove `input.name` from the hall: gate, then cascade.
///
/// A repo that is not in the manifest is blocked ([`Manifest::with_repo_removed`]
/// refuses it with `repo.not_found`), so a typo cannot silently "succeed". A
/// repo that is promoted or live-session-referenced is blocked naming every
/// blocker, unless `input.force` lifts the gate (S-DEREGISTER-SAFETY).
pub fn remove(ctx: &Ctx, input: RemoveInput) -> Outcome<RemoveOutcome> {
    let layout = discover_hall(ctx)?;
    let _repo_store = crate::action::repo::lock_store(&layout)?;
    let manifest = read_manifest(&layout)?;
    let git = git::System;

    let name = RepoName::new(input.name)?;
    // `with_repo_removed` both validates presence and produces the manifest we
    // write at the end — the canonical "not in ivar.json" failure comes free,
    // and the updated manifest is held until the teardown completes, so a
    // blocked run never rewrites the file.
    let updated = manifest.with_repo_removed(&name)?;

    // Gate (N-PREFLIGHT): collect every blocker before anything is touched.
    if !input.force {
        let blockers = collect_blockers(&layout, &name)?;
        if !blockers.is_empty() {
            return Err(gate_failure(&name, &blockers));
        }
    }

    let mut steps = Vec::new();
    let mut warnings = Vec::new();

    let features = features_promoting(&layout, &name, Feature::read)?;
    let bare = layout.repo_bare(&name);

    remove_feature_worktrees(
        &git,
        &name,
        &bare,
        &layout,
        &features,
        &mut steps,
        &mut warnings,
    )?;
    scrub_feature_promotions(&layout, &name, features, &mut steps, &mut warnings);
    repair_view_dir_symlinks(&layout, &name, &mut steps, &mut warnings, STEP_FAILED)?;
    remove_repo_dir(
        &layout,
        &name,
        name.as_str(),
        &mut steps,
        &mut warnings,
        STEP_FAILED,
    )?;
    forget_repo_in_graph(&layout, &name, &mut steps, &mut warnings, STEP_FAILED);

    // 6. The authoritative final steps. The manifest write failing aborts the
    //    verb — the repo is still declared, so a retry is safe — while provider
    //    regeneration is best-effort per provider, exactly as `ivar sync` runs
    //    it.
    Manifest::write(&layout, &updated)?;
    steps.push(Entry::new("hall", "ivar.json", Change::Updated));

    sync::sync_providers(&layout, &updated, &mut steps, &mut warnings);

    Ok(Report::with_warnings(
        RemoveOutcome {
            root: layout.root().to_path_buf(),
            name,
            steps,
        },
        warnings,
    ))
}

// 1. Feature-branch worktrees, removed through git so the bare's worktree
//    metadata goes with them. `--force` has been given, so git's dirty-
//    worktree refusal — the guard the gate exists to override — is lifted.
fn remove_feature_worktrees(
    git: &impl Git,
    name: &RepoName,
    bare: &Utf8Path,
    layout: &Layout,
    features: &[Feature],
    steps: &mut Vec<Entry>,
    warnings: &mut Vec<Warning>,
) -> Result<(), Failure> {
    for feature in features {
        let worktree = layout.repo_worktree(name, &feature.branch);
        let surface = format!("feature {}", feature.name);
        if !fs::is_dir(&worktree)? {
            // Never materialised; the promotion scrub below is the whole step.
            continue;
        }
        match git.remove_worktree(bare, &worktree) {
            Ok(()) => steps.push(Entry::new(
                &surface,
                format!("worktree {}", feature.branch),
                Change::Removed,
            )),
            Err(error) => record_step(
                steps,
                warnings,
                STEP_FAILED,
                &surface,
                format!("worktree {}", feature.branch),
                error.into(),
            ),
        }
    }
    Ok(())
}

// 2. Scrub the repo from every feature's promotion records.
fn scrub_feature_promotions(
    layout: &Layout,
    name: &RepoName,
    features: Vec<Feature>,
    steps: &mut Vec<Entry>,
    warnings: &mut Vec<Warning>,
) {
    for mut feature in features {
        let surface = format!("feature {}", feature.name);
        feature.demote(name);
        match feature.write(layout) {
            Ok(()) => steps.push(Entry::new(
                &surface,
                format!("promotion of `{name}`"),
                Change::Removed,
            )),
            Err(error) => record_step(
                steps,
                warnings,
                STEP_FAILED,
                &surface,
                format!("promotion of `{name}`"),
                error,
            ),
        }
    }
}

/// Every reason `name` cannot be removed yet: features promoting it, and live
/// session view dirs referencing it. Collected before any mutation.
fn collect_blockers(layout: &Layout, name: &RepoName) -> Result<Vec<String>, Failure> {
    let mut blockers = Vec::new();

    for feature in features_promoting(layout, name, Feature::read)? {
        blockers.push(format!("promoted into feature `{}`", feature.name));
    }

    for view_dir in live_view_dirs(layout)? {
        if view_dir_references(&view_dir, name)? {
            blockers.push(format!(
                "referenced by live session view dir `{}`",
                view_dir
            ));
        }
    }

    Ok(blockers)
}

/// The gate failure, naming every blocker and pointing at `--force`.
fn gate_failure(name: &RepoName, blockers: &[String]) -> Failure {
    Failure::blocked(
        "repo.in_use",
        format!("`{name}` cannot be removed while it is still referenced"),
    )
    .expected("the repo to be promoted in no feature and referenced by no live session")
    .actual(format!("still referenced: {}", blockers.join("; ")))
    .fix(FixAction::unsafe_(
        "repo.remove_force",
        format!(
            "Run `ivar repo remove --force {name}` to tear it down — worktrees, promotion records, and all — anyway."
        ),
    ))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/repo/remove.rs"]
mod tests;
