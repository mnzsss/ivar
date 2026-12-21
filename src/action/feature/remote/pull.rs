//! `ivar feature pull`: the feature as another machine last pushed it.
//!
//! Order: refuse local changes this machine never pushed (unless `--force`),
//! fetch the snapshot, restore it into `.pull-staging/`, refuse a child whose
//! parent is not here, take the run lock then the `feature.json` lock, move
//! each portable path into place (keeping this machine's `*.lock` files),
//! rewrite what names the other machine (the Run Receipt's paths, each
//! promotion's worktree state), bring every promoted repo onto the pushed
//! branch tip, write `remote.json`, and remove the staging dir. A promotion
//! the pulled `feature.json` no longer has is a warning; its worktree stays.
//!
//! A staging dir already there means an earlier pull stopped half way. This
//! pull redoes the whole thing from the snapshot and skips the local-change
//! check, which would otherwise read the half-applied files as local work.
//! Sessions and executor processes never travel: an active run is picked up
//! here by `execute start --resume` from a session of this machine.

use std::collections::BTreeMap;
use std::io;

use camino::Utf8Path;
use serde::Serialize;

use super::{hall_remote, snapshot_ref};
use crate::action::feature::promote::branch::remote_branch_to_adopt;
use crate::action::feature::promote::{self, PromoteInput};
use crate::action::{Ctx, discover_hall};
use crate::domain::feature::{Feature, RunReceipt, WorktreeState};
use crate::domain::name::{FeatureName, RepoName};
use crate::error::{Failure, FixAction, Outcome, Report, Warning, WriteHuman};
use crate::git::exec::FeatureRefs;
use crate::git::{self, Git, TargetState};
use crate::infra::fs;
use crate::store::feature::remote::RemoteRecord;
use crate::store::layout::{Layout, PORTABLE_PATHS};

mod local;

use local::{local_changes, local_changes_refused};

/// What `ivar feature pull` needs.
#[derive(Debug, Clone)]
pub struct PullInput {
    /// The feature's name, unvalidated. It need not exist here.
    pub feature: String,
    /// Discard local changes that were never pushed.
    pub force: bool,
}

/// What `ivar feature pull` did.
#[derive(Debug, Clone, Serialize)]
pub struct PullOutcome {
    /// The feature.
    pub feature: FeatureName,
    /// The snapshot commit now applied here.
    pub snapshot: String,
    /// Whether the feature did not exist on this machine before.
    pub created: bool,
    /// The repos now on the feature's branch here, in name order.
    pub promoted: Vec<RepoName>,
    /// Whether the pulled run can be resumed with `execute start --resume`.
    pub run_resumable: bool,
}

impl WriteHuman for PullOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        let state = if self.created { "new here" } else { "updated" };
        writeln!(
            w,
            "Pulled feature `{}` at snapshot {} ({state}), {} repos on its branch",
            self.feature,
            self.snapshot.get(..12).unwrap_or(&self.snapshot),
            self.promoted.len(),
        )?;
        if self.run_resumable {
            writeln!(
                w,
                "Its run can resume here: start a session, then \
                 `ivar feature execute start {} --resume`.",
                self.feature
            )?;
        }
        Ok(())
    }
}

/// Bring `input.feature` here as the hall remote holds it.
///
/// # Errors
///
/// Refuses (`Blocked`) with `feature.remote_absent`,
/// `feature.pull_local_changes`, `feature.pull_remote_absent` or
/// `feature.pull_parent_absent` before any portable file is replaced; fails
/// when git or a promotion fails, which a rerun finishes.
pub fn pull(ctx: &Ctx, input: PullInput) -> Outcome<PullOutcome> {
    let layout = discover_hall(ctx)?;
    let name = FeatureName::new(input.feature)?;
    let git = git::System;
    let hall = layout.root();
    let remote = hall_remote(&layout, &git)?;
    let staging = layout.pull_staging_dir(&name);
    let resuming = fs::exists(&staging)?;
    let created = !fs::exists(&layout.feature_dir(&name).join("feature.json"))?;
    if !input.force && !resuming && !created {
        let changes = local_changes(&git, &layout, &name)?;
        if !changes.is_empty() {
            return Err(local_changes_refused(&name, &changes));
        }
    }

    let sha = git
        .fetch_ref(hall, &remote, &snapshot_ref(&name))?
        .ok_or_else(|| remote_absent(&name))?;
    fs::remove_path(&staging)?;
    git.restore_snapshot(hall, &sha, &staging)?;
    let staged = match staged_feature(&staging) {
        Ok(staged) => staged,
        Err(failure) => {
            fs::remove_path(&staging)?;
            return Err(failure);
        }
    };
    if let Some(parent) = &staged.parent
        && Feature::read(&layout, parent)?.is_none()
    {
        fs::remove_path(&staging)?;
        if created {
            fs::remove_empty_dir(&layout.feature_dir(&name))?;
        }
        return Err(parent_absent(&name, parent));
    }

    // The execute verbs' run lock: no run step reads or writes `execution/`
    // while it is replaced and its receipt rewritten. Then the lock of
    // `Feature::update`, in the execute verbs' order, so no update lands
    // between the rename of `feature.json` and the files beside it.
    let run_lock = crate::action::execute::lock_run(&layout, &name)?;
    let feature_lock = Feature::lock(&layout, &name)?;
    let mut warnings = dropped_promotions(&layout, &name, &staged)?;
    move_into_place(&staging, &layout.feature_dir(&name))?;
    drop(feature_lock);
    warnings.extend(rewrite_receipt(&layout, &name)?);
    drop(run_lock);
    Feature::update(&layout, &name, |feature| {
        for promotion in feature.promotions.values_mut() {
            promotion.worktree = WorktreeState::Pending;
        }
        Ok(())
    })?;
    let (promoted, promote_warnings, branches) =
        promote_all(ctx, &git, &layout, &name, input.force)?;
    warnings.extend(promote_warnings);
    // Recorded after the rewrite and the promotions: this is what "nothing
    // changed here" is measured against from now on.
    let tree = git.portable_tree(hall, &layout.feature_dir(&name), PORTABLE_PATHS)?;
    let record = RemoteRecord {
        snapshot: Some(sha.clone()),
        tree: Some(tree),
        branches,
        ..RemoteRecord::default()
    };
    record.write(&layout, &name)?;
    fs::remove_path(&staging)?;

    let run_resumable = RunReceipt::read(&layout, &name)?.is_some_and(|run| run.holds_lock());
    Ok(Report::with_warnings(
        PullOutcome {
            feature: name,
            snapshot: sha,
            created,
            promoted,
            run_resumable,
        },
        warnings,
    ))
}

/// One `feature.pull_promotion_dropped` warning per repo promoted here
/// that the pulled `feature.json` no longer promotes: nothing removes its
/// worktree, which stays on disk off the feature.
fn dropped_promotions(
    layout: &Layout,
    name: &FeatureName,
    staged: &Feature,
) -> Result<Vec<Warning>, Failure> {
    let Some(here) = Feature::read(layout, name)? else {
        return Ok(Vec::new());
    };
    Ok(here
        .promotions
        .keys()
        .filter(|repo| !staged.promotions.contains_key(*repo))
        .map(|repo| {
            let worktree = layout.repo_worktree(repo, &here.branch);
            Warning::new(
                "feature.pull_promotion_dropped",
                repo.as_str(),
                format!(
                    "the pulled `{name}` no longer promotes `{repo}`; its worktree \
                     `{worktree}` is left on disk"
                ),
            )
        })
        .collect())
}

/// The pulled `feature.json`, read from staging before anything moves,
/// through the versioned store: a newer version is refused, an older one
/// migrated.
fn staged_feature(staging: &Utf8Path) -> Result<Feature, Failure> {
    Feature::read_at(&staging.join("feature.json"))?.ok_or_else(|| {
        Failure::failed(
            "feature.pull_snapshot_invalid",
            "the pulled snapshot has no `feature.json`",
        )
    })
}

/// Replace every portable path of `dir` with the staged one; a path the
/// snapshot lacks is removed here too. Renames stay on one filesystem.
fn move_into_place(staging: &Utf8Path, dir: &Utf8Path) -> Result<(), Failure> {
    for path in PORTABLE_PATHS {
        replace_keeping_locks(&staging.join(path), &dir.join(path))?;
    }
    Ok(())
}

/// Replace `to` with `from` (absent: remove `to`), leaving every `*.lock`
/// file directly inside a `to` directory in place: a lock is this machine's,
/// possibly held, and never part of a snapshot.
fn replace_keeping_locks(from: &Utf8Path, to: &Utf8Path) -> Result<(), Failure> {
    if fs::is_dir(to)? {
        let mut locks = false;
        for entry in fs::read_dir(to)? {
            if entry.as_str().ends_with(".lock") && fs::is_file(&entry)? {
                locks = true;
            } else {
                fs::remove_path(&entry)?;
            }
        }
        if locks {
            if fs::is_dir(from)? {
                for entry in fs::read_dir(from)? {
                    if let Some(file) = entry.file_name() {
                        fs::rename(&entry, &to.join(file))?;
                    }
                }
            }
            return Ok(());
        }
    }
    fs::remove_path(to)?;
    if fs::exists(from)? {
        if let Some(parent) = to.parent() {
            fs::ensure_dir(parent)?;
        }
        fs::rename(from, to)?;
    }
    Ok(())
}

/// Point the pulled Run Receipt at this hall's layout: a plan path under
/// the other hall's feature dir and every baseline worktree. A plan path
/// anywhere else is kept with a warning; nothing says where it is here.
fn rewrite_receipt(layout: &Layout, name: &FeatureName) -> Result<Vec<Warning>, Failure> {
    let Some(mut receipt) = RunReceipt::read(layout, name)? else {
        return Ok(Vec::new());
    };
    let mut warnings = Vec::new();
    let branch = Feature::read_or_not_found(layout, name)?.branch;
    let marker = format!("/.ivar/features/{name}/");
    let plan = receipt.plan_path.as_str();
    if let Some(at) = plan.rfind(&marker) {
        receipt.plan_path = layout.feature_dir(name).join(&plan[at + marker.len()..]);
    } else {
        warnings.push(Warning::new(
            "feature.pull_plan_path_kept",
            name.as_str(),
            format!(
                "the run's plan `{plan}` is outside the feature dir, kept as the other \
                 machine named it"
            ),
        ));
    }
    for (repo, baseline) in &mut receipt.baseline.repos {
        baseline.worktree = layout.repo_worktree(&RepoName::new(repo.clone())?, &branch);
    }
    receipt.write(layout)?;
    Ok(warnings)
}

/// The repos on the branch, the warnings, and each repo's remote tip.
type Promoted = (Vec<RepoName>, Vec<Warning>, BTreeMap<String, String>);

/// Bring every promoted repo onto the pushed branch tip: promote (which
/// adopts `origin/<branch>`), or mark a worktree already here ready; then
/// fast-forward a clean branch that is behind, or reset it under `--force`.
fn promote_all(
    ctx: &Ctx,
    git: &impl Git,
    layout: &Layout,
    name: &FeatureName,
    force: bool,
) -> Result<Promoted, Failure> {
    let feature = Feature::read_or_not_found(layout, name)?;
    let branch = feature.branch.to_string();
    let (mut promoted, mut warnings, mut tips) = (Vec::new(), Vec::new(), BTreeMap::new());
    for repo in feature.promotions.keys() {
        let worktree = layout.repo_worktree(repo, &feature.branch);
        if git.target_state(&worktree)? == TargetState::Repository {
            Feature::update(layout, name, |stored| {
                if let Some(promotion) = stored.promotions.get_mut(repo) {
                    promotion.worktree = WorktreeState::Ready;
                }
                Ok(())
            })?;
        } else {
            let input = PromoteInput {
                feature: name.to_string(),
                repo: repo.to_string(),
                base: None,
            };
            warnings.extend(promote::promote(ctx, input)?.warnings);
        }
        let bare = layout.repo_bare(repo);
        // Fetches the bare. The branch is local by now, so this answers
        // `None`; the fetch is what makes the tracking ref current.
        remote_branch_to_adopt(git, layout, repo, &feature.branch)?;
        let remote_tip = match git.revision_commit(&bare, &format!("refs/remotes/origin/{branch}"))
        {
            Ok(tip) => tip,
            // No tracking ref: only the remote says whether the branch is
            // absent there (nothing to bring) or the read failed.
            Err(error) => {
                if git.remote_branch_tip(&bare, "origin", &branch)?.is_none() {
                    promoted.push(repo.clone());
                    continue;
                }
                return Err(error.into());
            }
        };
        let local = git.revision_commit(&bare, &branch)?;
        if local != remote_tip {
            if git.is_ancestor(&bare, &local, &remote_tip)? {
                git.fast_forward_to(&worktree, &remote_tip)?;
            } else if force {
                git.reset_hard(&worktree, &remote_tip)?;
            } else {
                warnings.push(Warning::new(
                    "feature.pull_branch_diverged",
                    repo.as_str(),
                    format!(
                        "`{branch}` here has commits the remote lacks; left at {local}, \
                         remote at {remote_tip}"
                    ),
                ));
            }
        }
        tips.insert(repo.to_string(), remote_tip);
        promoted.push(repo.clone());
    }
    Ok((promoted, warnings, tips))
}

fn remote_absent(name: &FeatureName) -> Failure {
    Failure::blocked(
        "feature.pull_remote_absent",
        format!("the hall remote has no snapshot of `{name}`"),
    )
    .expected(format!("`{}` on the hall remote", snapshot_ref(name)))
    .actual("no such ref")
    .fix(FixAction::safe(
        "feature.push_first",
        format!("Run `ivar feature push {name}` on the machine that has it."),
    ))
}

fn parent_absent(name: &FeatureName, parent: &FeatureName) -> Failure {
    Failure::blocked(
        "feature.pull_parent_absent",
        format!("`{name}` is a child of `{parent}`, which is not on this machine"),
    )
    .expected("the parent feature present before its child")
    .actual(format!("no `{parent}` here"))
    .fix(FixAction::safe(
        "feature.pull_parent_first",
        format!("Pull the parent first: `ivar feature pull {parent}`."),
    ))
}
