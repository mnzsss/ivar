//! `ivar feature push`: every promoted repo's branch, then the snapshot ref,
//! then `remote.json`.
//!
//! Everything that can refuse is checked before anything is sent (dirty
//! worktrees, then every lease), so a refusal pushes nothing. Branches go
//! before the snapshot, so the remote never holds a snapshot that names
//! commits it lacks, and `remote.json` is written last, so it only claims what
//! landed. A rerun after an interruption finds a branch already at its tip
//! (sent nothing) and a snapshot already on the remote (sent nothing).
//!
//! A lease is the tip this machine last pushed or pulled (`remote.json`). A
//! remote tip that differs from it and from what this machine is about to
//! send means another machine pushed: refused, unless `--force`, which
//! replaces the tip read during this run's checks and nothing newer.

use std::io;

use camino::Utf8PathBuf;
use serde::Serialize;

use super::{hall_remote, snapshot_ref};
use crate::action::{Ctx, discover_hall, read_manifest};
use crate::domain::feature::{Feature, RunReceipt};
use crate::domain::name::{BranchName, FeatureName, RepoName};
use crate::error::{Failure, FixAction, Outcome, Report, Status, Warning, WriteHuman};
use crate::git::exec::FeatureRefs;
use crate::git::{self, Git, TargetState};
use crate::store::feature::remote::RemoteRecord;
use crate::store::layout::{Layout, PORTABLE_PATHS};

/// What `ivar feature push` needs.
#[derive(Debug, Clone)]
pub struct PushInput {
    /// The feature's name, unvalidated.
    pub feature: String,
    /// Replace a remote tip another machine pushed, leased on the tip read
    /// during this run's checks.
    pub force: bool,
}

/// One promoted repo's feature branch after the push.
#[derive(Debug, Clone, Serialize)]
pub struct PushedBranch {
    /// The repo.
    pub repo: RepoName,
    /// The feature branch.
    pub branch: BranchName,
    /// The branch's tip, now on the repo's remote.
    pub sha: String,
    /// `false` when the remote already held `sha`, so nothing was sent.
    pub pushed: bool,
}

/// What `ivar feature push` did.
#[derive(Debug, Clone, Serialize)]
pub struct PushOutcome {
    /// The feature.
    pub feature: FeatureName,
    /// The snapshot commit `refs/ivar/features/<feature>` now names.
    pub snapshot: String,
    /// Whether this push made a new snapshot commit.
    pub snapshot_created: bool,
    /// Every promoted repo whose branch exists here, in name order.
    pub branches: Vec<PushedBranch>,
    /// Whether the feature has a run `execute start --resume` can pick up.
    pub run_active: bool,
}

impl WriteHuman for PushOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        let sent = self.branches.iter().filter(|branch| branch.pushed).count();
        let state = if self.snapshot_created {
            "new"
        } else {
            "unchanged"
        };
        writeln!(
            w,
            "Pushed feature `{}`: snapshot {} ({state}), {sent} of {} branches sent",
            self.feature,
            self.snapshot.get(..12).unwrap_or(&self.snapshot),
            self.branches.len(),
        )?;
        if self.run_active {
            writeln!(
                w,
                "Its run travels with it. On the other machine: `ivar feature pull {0}`, \
                 start a session, then `ivar feature execute start {0} --resume`.",
                self.feature
            )?;
        }
        Ok(())
    }
}

/// What `sync_feature` pushes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncScope {
    /// Every promoted branch, then the snapshot: what `feature push` does.
    SnapshotAndBranches,
    /// The snapshot ref only: hall sync never pushes code.
    SnapshotOnly,
}

/// Push `input.feature`'s branches and snapshot.
///
/// # Errors
///
/// Refuses (`Blocked`) with `feature.remote_absent`, `feature.push_dirty` or
/// `feature.push_remote_moved` before anything is sent; fails when git
/// refuses a push.
pub fn push(ctx: &Ctx, input: PushInput) -> Outcome<PushOutcome> {
    let layout = discover_hall(ctx)?;
    let feature = FeatureName::new(input.feature)?;
    let scope = SyncScope::SnapshotAndBranches;
    push_feature(&layout, &git::System, &feature, input.force, scope).map(Report::new)
}

/// The best-effort push run after a checkpoint, a pause or a hall sync. It
/// never fails its caller: every refusal or failure becomes one warning, and
/// `auto_push: false` in `ivar.json` turns it off.
#[must_use]
pub fn sync_feature(layout: &Layout, feature: &FeatureName, scope: SyncScope) -> Vec<Warning> {
    match read_manifest(layout) {
        Ok(manifest) if !manifest.auto_push() => return Vec::new(),
        Ok(_) => {}
        Err(failure) => return vec![sync_warning(feature, &failure)],
    }
    match push_feature(layout, &git::System, feature, false, scope) {
        Ok(_) => Vec::new(),
        Err(failure) => vec![sync_warning(feature, &failure)],
    }
}

/// `sync_feature`'s warnings in a caller's words: `feature.sync_refused`
/// becomes `refused`, any other code `failed`.
pub(crate) fn recode(
    warnings: Vec<Warning>,
    refused: &'static str,
    failed: &'static str,
) -> Vec<Warning> {
    warnings
        .into_iter()
        .map(|warning| {
            let code = if warning.code == "feature.sync_refused" {
                refused
            } else {
                failed
            };
            Warning::new(code, warning.subject, warning.what)
        })
        .collect()
}

fn sync_warning(feature: &FeatureName, failure: &Failure) -> Warning {
    let code = if failure.status == Status::Blocked {
        "feature.sync_refused"
    } else {
        "feature.sync_failed"
    };
    Warning::new(
        code,
        feature.as_str(),
        format!(
            "not pushed: {} ({}); `ivar feature push {feature}` retries it",
            failure.what, failure.code
        ),
    )
}

fn push_feature<G: Git + FeatureRefs>(
    layout: &Layout,
    git: &G,
    name: &FeatureName,
    force: bool,
    scope: SyncScope,
) -> Result<PushOutcome, Failure> {
    let feature = Feature::read_or_not_found(layout, name)?;
    let remote = hall_remote(layout, git)?;
    let refname = snapshot_ref(name);
    let mut record = RemoteRecord::read(layout, name)?;
    let branches = match scope {
        SyncScope::SnapshotAndBranches => plan_branches(layout, git, &feature, &record, force)?,
        SyncScope::SnapshotOnly => Vec::new(),
    };
    let snapshot = plan_snapshot(layout, git, name, &remote, &refname, &record, force)?;

    for branch in &branches {
        send_branch(git, branch)?;
    }
    if snapshot.send {
        git.push_ref_with_lease(
            layout.root(),
            &remote,
            &snapshot.sha,
            &refname,
            snapshot.observed.as_deref(),
        )?;
    }

    record.snapshot = Some(snapshot.sha.clone());
    record.tree = Some(snapshot.tree);
    for branch in &branches {
        record
            .branches
            .insert(branch.repo.to_string(), branch.local.clone());
    }
    record.write(layout, name)?;

    let run_active = RunReceipt::read(layout, name)?.is_some_and(|run| run.holds_lock());
    Ok(PushOutcome {
        feature: name.clone(),
        snapshot: snapshot.sha,
        snapshot_created: snapshot.created,
        branches: branches
            .into_iter()
            .map(|plan| PushedBranch {
                pushed: plan.observed.as_deref() != Some(plan.local.as_str()),
                repo: plan.repo,
                branch: plan.branch,
                sha: plan.local,
            })
            .collect(),
        run_active,
    })
}

/// One branch to send, decided before anything is sent.
struct BranchPlan {
    repo: RepoName,
    bare: Utf8PathBuf,
    url: String,
    branch: BranchName,
    local: String,
    /// The remote tip read during the checks.
    observed: Option<String>,
    /// The tip a replacing push leases on: the observed tip, when this
    /// machine recorded the branch or `--force` was given; otherwise `None`
    /// and a plain push, reached only when the remote tip is absent or an
    /// ancestor of the local one (anything else was refused as moved).
    lease: Option<String>,
}

fn plan_branches(
    layout: &Layout,
    git: &impl Git,
    feature: &Feature,
    record: &RemoteRecord,
    force: bool,
) -> Result<Vec<BranchPlan>, Failure> {
    let manifest = read_manifest(layout)?;
    let branch = feature.branch.to_string();
    let (mut plans, mut dirty, mut moved) = (Vec::new(), Vec::new(), Vec::new());
    for repo in feature.promotions.keys() {
        let Some(declared) = manifest
            .repos()
            .iter()
            .find(|declared| declared.name() == repo)
        else {
            continue;
        };
        let bare = layout.repo_bare(repo);
        if !git.list_branches(&bare)?.contains(&branch) {
            continue;
        }
        let worktree = layout.repo_worktree(repo, &feature.branch);
        if git.target_state(&worktree)? == TargetState::Repository
            && git.worktree_dirty(&worktree)?
        {
            dirty.push(format!("`{repo}` at `{worktree}`"));
            continue;
        }
        let local = git.revision_commit(&bare, &branch)?;
        let observed = git.remote_branch_tip(&bare, declared.url(), &branch)?;
        let seen = record.branches.get(repo.as_str());
        if let Some(now) = observed.as_ref()
            && *now != local
            && !force
        {
            // Never recorded on this machine: the remote tip counts as moved
            // unless the local tip already contains it. A commit this bare
            // does not hold is a git error, which counts as moved too (never
            // a raw non-fast-forward from git), with git's sentence shown.
            let moved_here = match seen {
                Some(seen) => (now != seen).then(String::new),
                None => match git.is_ancestor(&bare, now, &local) {
                    Ok(contained) => (!contained).then(String::new),
                    Err(error) => Some(format!(" (could not compare with the local tip: {error})")),
                },
            };
            if let Some(cause) = moved_here {
                let last = seen.map_or("nothing", String::as_str);
                moved.push(format!(
                    "`{repo}` branch `{branch}`: last seen at {last}, now at {now}{cause}"
                ));
            }
        }
        let lease = observed.clone().filter(|_| force || seen.is_some());
        plans.push(BranchPlan {
            repo: repo.clone(),
            bare,
            url: declared.url().to_owned(),
            branch: feature.branch.clone(),
            local,
            observed,
            lease,
        });
    }
    if !dirty.is_empty() {
        return Err(Failure::blocked(
            "feature.push_dirty",
            format!("uncommitted changes in {}", dirty.join(", ")),
        )
        .expected("every promoted worktree committed")
        .actual("a push carries commits, never a working tree")
        .fix(FixAction::safe(
            "feature.commit_first",
            format!(
                "Commit the changes (or run `/ivar-checkpoint`), then `ivar feature push {}`.",
                feature.name
            ),
        )));
    }
    if !moved.is_empty() {
        return Err(remote_moved(&feature.name, &moved));
    }
    Ok(plans)
}

fn send_branch(git: &impl Git, plan: &BranchPlan) -> Result<(), Failure> {
    if plan.observed.as_deref() == Some(plan.local.as_str()) {
        return Ok(());
    }
    let to = format!("refs/heads/{}", plan.branch);
    match plan.lease.as_deref() {
        Some(lease) => {
            git.push_with_lease(&plan.bare, &plan.url, plan.branch.as_str(), &to, lease)?;
        }
        None => git.push(&plan.bare, &plan.url, plan.branch.as_str(), &to)?,
    }
    Ok(())
}

struct SnapshotPlan {
    sha: String,
    /// `portable_tree` of the files now: what `remote.json` records.
    tree: String,
    observed: Option<String>,
    send: bool,
    created: bool,
}

fn plan_snapshot(
    layout: &Layout,
    git: &impl FeatureRefs,
    name: &FeatureName,
    remote: &str,
    refname: &str,
    record: &RemoteRecord,
    force: bool,
) -> Result<SnapshotPlan, Failure> {
    let hall = layout.root();
    let source = layout.feature_dir(name);
    let observed = git
        .list_remote_refs(hall, remote, refname)?
        .into_iter()
        .find(|(listed, _)| listed == refname)
        .map(|(_, sha)| sha);
    let parent = record.snapshot.as_deref();
    let tree = git.portable_tree(hall, &source, PORTABLE_PATHS)?;
    // Nothing changed here since the last push or pull, and the remote still
    // holds what this machine saw: no commit, nothing to send. The tree, not
    // the snapshot's, is the comparison: after a pull the receipt names this
    // machine's paths, so the files legitimately differ from the snapshot.
    if record.tree.as_deref() == Some(tree.as_str())
        && let Some(seen) = parent
        && observed.as_deref() == Some(seen)
    {
        let sha = seen.to_owned();
        return Ok(SnapshotPlan {
            sha,
            tree,
            observed,
            send: false,
            created: false,
        });
    }
    if let Some(now) = observed.as_deref()
        && Some(now) != parent
    {
        // A snapshot this machine pushed before an interruption kept it out
        // of the record holds exactly these files: nothing to send. One this
        // machine does not have is a git error, which counts as moved, with
        // git's sentence shown.
        let cause = match git.snapshot_tree_matches(hall, &source, PORTABLE_PATHS, now) {
            Ok(true) => {
                let sha = now.to_owned();
                return Ok(SnapshotPlan {
                    sha,
                    tree,
                    observed,
                    send: false,
                    created: false,
                });
            }
            Ok(false) => String::new(),
            Err(error) => format!(" (could not compare with the files here: {error})"),
        };
        if !force {
            let last = parent.unwrap_or("nothing");
            return Err(remote_moved(
                name,
                &[format!(
                    "snapshot `{refname}`: last seen at {last}, now at {now}{cause}"
                )],
            ));
        }
    }
    let message = format!("ivar: snapshot {name}");
    let sha = git.snapshot_commit(hall, &source, PORTABLE_PATHS, parent, &message)?;
    let created = parent != Some(sha.as_str());
    let send = observed.as_deref() != Some(sha.as_str());
    Ok(SnapshotPlan {
        sha,
        tree,
        observed,
        send,
        created,
    })
}

fn remote_moved(feature: &FeatureName, moved: &[String]) -> Failure {
    Failure::blocked(
        "feature.push_remote_moved",
        format!(
            "the remote moved since this machine last pushed or pulled `{feature}`: {}",
            moved.join("; ")
        ),
    )
    .expected("each remote tip where this machine last saw it")
    .actual("another machine pushed after this one last pushed or pulled")
    .fix(FixAction::safe(
        "feature.pull_first",
        format!("Take the other machine's work with `ivar feature pull {feature}`."),
    ))
    .fix(FixAction::unsafe_(
        "feature.push_force",
        format!("Or replace it with `ivar feature push {feature} --force`."),
    ))
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/feature/remote/push.rs"]
mod tests;
