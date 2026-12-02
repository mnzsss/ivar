//! What `feature pull` refuses to overwrite: local changes this machine
//! never pushed.

use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8Path;

use crate::action::read_manifest;
use crate::domain::feature::Feature;
use crate::domain::name::{FeatureName, RepoName};
use crate::error::{Failure, FixAction};
use crate::git::exec::FeatureRefs;
use crate::git::{Git, TargetState};
use crate::infra::fs;
use crate::store::feature::remote::RemoteRecord;
use crate::store::layout::{Layout, PORTABLE_PATHS};

/// What this machine changed and never pushed: portable files whose tree
/// differs from the one recorded at the last push or pull, branch tips that
/// moved from the recorded ones, and uncommitted worktree changes. A feature
/// here that was never pushed or pulled is all local change.
pub(super) fn local_changes(
    git: &(impl Git + FeatureRefs),
    layout: &Layout,
    name: &FeatureName,
) -> Result<Vec<String>, Failure> {
    let record = RemoteRecord::read(layout, name)?;
    let Some(recorded_tree) = record.tree.as_deref() else {
        return Ok(vec![format!(
            "`{name}` exists here and was never pushed or pulled"
        )]);
    };
    let mut changes = Vec::new();
    let dir = layout.feature_dir(name);
    if git.portable_tree(layout.root(), &dir, PORTABLE_PATHS)? != recorded_tree {
        let named = changed_files(git, layout, name, recorded_tree);
        if named.is_empty() {
            changes.push(format!("portable files of `{name}`"));
        }
        changes.extend(named);
    }
    let feature = Feature::read_or_not_found(layout, name)?;
    let branch = feature.branch.to_string();
    for (repo, recorded) in &record.branches {
        let repo = RepoName::new(repo.clone())?;
        let bare = layout.repo_bare(&repo);
        // A repo demoted since the record was written is no longer the feature's.
        if !feature.promotions.contains_key(&repo)
            || git.target_state(&bare)? != TargetState::Repository
            || !git.list_branches(&bare)?.contains(&branch)
        {
            continue;
        }
        let tip = git.revision_commit(&bare, &branch)?;
        if &tip != recorded {
            changes.push(format!(
                "`{repo}`: `{branch}` at {tip}, last pushed or pulled at {recorded}"
            ));
        }
        let worktree = layout.repo_worktree(&repo, &feature.branch);
        if git.target_state(&worktree)? == TargetState::Repository
            && git.worktree_dirty(&worktree)?
        {
            changes.push(format!("`{repo}`: uncommitted changes in `{worktree}`"));
        }
    }
    changes.extend(unrecorded_changes(git, layout, &feature, &record)?);
    Ok(changes)
}

/// The same check for a repo promoted here that `remote.json` never
/// recorded, so has no recorded tip: a dirty worktree, or a branch tip its
/// remote does not hold (absent there, or not contained in the remote tip).
fn unrecorded_changes(
    git: &impl Git,
    layout: &Layout,
    feature: &Feature,
    record: &RemoteRecord,
) -> Result<Vec<String>, Failure> {
    let manifest = read_manifest(layout)?;
    let branch = feature.branch.to_string();
    let mut changes = Vec::new();
    for repo in feature.promotions.keys() {
        let bare = layout.repo_bare(repo);
        if record.branches.contains_key(repo.as_str())
            || git.target_state(&bare)? != TargetState::Repository
        {
            continue;
        }
        let worktree = layout.repo_worktree(repo, &feature.branch);
        if git.target_state(&worktree)? == TargetState::Repository
            && git.worktree_dirty(&worktree)?
        {
            changes.push(format!("`{repo}`: uncommitted changes in `{worktree}`"));
        }
        let Some(declared) = manifest.repos().iter().find(|d| d.name() == repo) else {
            continue;
        };
        if !git.list_branches(&bare)?.contains(&branch) {
            continue;
        }
        let tip = git.revision_commit(&bare, &branch)?;
        // `None`: on the remote. A remote tip this bare lacks cannot be
        // compared, which counts as a change, with git's sentence.
        let missing = match git.remote_branch_tip(&bare, declared.url(), &branch)? {
            Some(remote) if remote == tip => None,
            Some(remote) => match git.is_ancestor(&bare, &tip, &remote) {
                Ok(true) => None,
                Ok(false) => Some(format!("its remote is at {remote}")),
                Err(error) => Some(format!("could not compare with {remote}: {error}")),
            },
            None => Some("its remote has no such branch".to_owned()),
        };
        if let Some(why) = missing {
            changes.push(format!(
                "`{repo}`: `{branch}` at {tip}, promoted here and not pushed ({why})"
            ));
        }
    }
    Ok(changes)
}

/// Name the portable files that differ from the recorded tree, restored
/// into a temp dir. Naming is best effort: a tree object git has since
/// pruned names nothing, and the caller still refuses on the tree ids.
fn changed_files(
    git: &impl FeatureRefs,
    layout: &Layout,
    name: &FeatureName,
    recorded_tree: &str,
) -> Vec<String> {
    let named = || -> Result<Vec<String>, Failure> {
        let temp = fs::TempDir::new()?;
        git.restore_snapshot(layout.root(), recorded_tree, temp.path())?;
        let before = portable_files(temp.path())?;
        let now = portable_files(&layout.feature_dir(name))?;
        let paths: BTreeSet<&String> = before.keys().chain(now.keys()).collect();
        Ok(paths
            .into_iter()
            .filter(|path| before.get(*path) != now.get(*path))
            .map(|path| format!("`{path}`"))
            .collect())
    };
    named().unwrap_or_default()
}

/// Every file under the portable paths of `dir`, relative path to bytes.
/// Lock files are left out, as `portable_tree` leaves them out.
fn portable_files(dir: &Utf8Path) -> Result<BTreeMap<String, Vec<u8>>, Failure> {
    let mut files = BTreeMap::new();
    for path in PORTABLE_PATHS {
        // An absent path yields one walk error and nothing else: nothing there.
        for entry in walkdir::WalkDir::new(dir.join(path).as_std_path())
            .into_iter()
            .flatten()
        {
            let Some(file) = Utf8Path::from_path(entry.path()) else {
                continue;
            };
            if !entry.file_type().is_file() || file.as_str().ends_with(".lock") {
                continue;
            }
            let Ok(relative) = file.strip_prefix(dir) else {
                continue;
            };
            files.insert(
                relative.to_string(),
                fs::read_bytes(file)?.unwrap_or_default(),
            );
        }
    }
    Ok(files)
}

pub(super) fn local_changes_refused(name: &FeatureName, changes: &[String]) -> Failure {
    Failure::blocked(
        "feature.pull_local_changes",
        format!(
            "`{name}` has changes here that were never pushed: {}",
            changes.join("; ")
        ),
    )
    .expected("the feature here as this machine last pushed or pulled it")
    .actual(format!(
        "{} change(s) the hall remote does not have",
        changes.len()
    ))
    .fix(FixAction::safe(
        "feature.push_first",
        format!("Push them first with `ivar feature push {name}`."),
    ))
    .fix(FixAction::unsafe_(
        "feature.pull_force",
        format!("Or discard them with `ivar feature pull {name} --force`."),
    ))
}
