use camino::Utf8PathBuf;
use serde::{Deserialize, Serialize};

use crate::action::feature::pull_requests;
use crate::domain::feature::Feature;
use crate::domain::name::{BranchName, FeatureName, RepoName};
use crate::error::Failure;
use crate::git::Git;
use crate::infra::fs;
use crate::infra::git_url::hide_credentials;
use crate::store::layout::Layout;
use crate::store::manifest::{Manifest, Repo};
use crate::store::workflow_state::Held;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct RepoRenamePlan {
    pub(super) repo: RepoName,
    pub(super) old_worktree: Utf8PathBuf,
    pub(super) new_worktree: Utf8PathBuf,
    pub(super) old_branch: BranchName,
    pub(super) new_branch: BranchName,
    /// The declared address with its credential hidden, since a plan is written
    /// to the marker. Git takes [`Self::remote`].
    pub(super) old_remote: Option<String>,
    pub(super) old_remote_tip: Option<String>,
}

impl RepoRenamePlan {
    /// The address git reaches this repo's remote at: the one `ivar.json`
    /// declares while the plan still names it, else what the plan holds.
    pub(super) fn remote<'a>(&'a self, manifest: &'a Manifest) -> Option<&'a str> {
        let planned = self.old_remote.as_deref()?;
        let declared = manifest
            .repos()
            .iter()
            .find(|declared| declared.name() == &self.repo)
            .map(Repo::url)
            .filter(|url| hide_credentials(url) == planned);
        Some(declared.unwrap_or(planned))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct RenamePlan {
    pub(super) old_feature: Feature,
    pub(super) new_name: FeatureName,
    pub(super) new_branch: BranchName,
    pub(super) old_dir: Utf8PathBuf,
    pub(super) new_dir: Utf8PathBuf,
    pub(super) repos: Vec<RepoRenamePlan>,
    /// The snapshot ref to move. Absent from a marker written before the ref
    /// existed, which then resumes with nothing to move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) snapshot: Option<super::snapshot::SnapshotMove>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Blocker {
    pub(super) scope: String,
    pub(super) subject: String,
    pub(super) explanation: String,
}

/// The routing state keys a writer reservation by the feature's name, and a
/// new name would orphan it: another writer could then take the same
/// checkout. Reconcile the reservations first.
///
/// `routing` is the state held by the caller for the whole rename, so no
/// reservation can be made under the old name between this check and the
/// identity change.
///
/// A rename resumed from its marker asks the same question: a writer may have
/// reserved the packet while no rename process held the state.
pub(super) fn open_writers_blocker(
    routing: &Held,
    old_name: &FeatureName,
    new_name: &FeatureName,
) -> Option<Blocker> {
    if new_name == old_name {
        return None;
    }
    let open = routing.open_writers(old_name.as_str());
    if open.is_empty() {
        return None;
    }
    let tasks: Vec<&str> = open.iter().map(|w| w.task.as_str()).collect();
    Some(Blocker {
        scope: "workflow".to_owned(),
        subject: old_name.to_string(),
        explanation: format!(
            "Open writer reservations for task(s) {}. Reconcile them first: \
             `ivar workflow writers {}` lists them, and `ivar workflow record` \
             releases each once its writer has stopped.",
            tasks.join(", "),
            old_name
        ),
    })
}

pub(super) fn build(
    layout: &Layout,
    routing: &Held,
    manifest: &Manifest,
    git: &impl Git,
    source: &Feature,
    new_name: FeatureName,
    new_branch_input: Option<&BranchName>,
) -> Result<(RenamePlan, Vec<Blocker>), Failure> {
    let mut blockers = Vec::new();
    let new_branch = new_branch_input.map_or_else(|| source.branch.clone(), Clone::clone);

    // R-FEATURE-COLLISIONS: occupied `.ivar/features/<new-name>`
    let new_dir = layout.feature_dir(&new_name);
    if new_name != source.name && fs::is_dir(&new_dir)? {
        blockers.push(Blocker {
            scope: "feature".to_owned(),
            subject: new_name.to_string(),
            explanation: format!("Feature directory `{new_dir}` already exists."),
        });
    }

    blockers.extend(open_writers_blocker(routing, &source.name, &new_name));

    let mut repo_plans = Vec::new();

    for repo_name in source.promotions.keys() {
        let repo = match manifest.repos().iter().find(|r| r.name() == repo_name) {
            Some(r) => r,
            None => {
                blockers.push(Blocker {
                    scope: "repository".to_owned(),
                    subject: repo_name.to_string(),
                    explanation: "Repository not found in manifest.".to_owned(),
                });
                continue;
            }
        };

        // R-REPO-PREFLIGHT: resolve current worktree, check conflict
        let old_worktree = layout.repo_worktree(repo_name, &source.branch);
        let new_worktree = layout.repo_worktree(repo_name, &new_branch);

        if git.worktree_git_dir(&old_worktree).is_err() {
            blockers.push(Blocker {
                scope: "repository".to_owned(),
                subject: repo_name.to_string(),
                explanation: format!("Worktree `{old_worktree}` is not registered by Git."),
            });
        }

        if new_branch != source.branch && fs::is_dir(&new_worktree)? {
            blockers.push(Blocker {
                scope: "repository".to_owned(),
                subject: repo_name.to_string(),
                explanation: format!("Target worktree `{new_worktree}` already exists."),
            });
        }

        // R-REMOTE-PREFLIGHT
        let bare = layout.repo_bare(repo_name);
        let remote = repo.url();
        let old_remote_tip = git.remote_branch_tip(&bare, remote, source.branch.as_str())?;

        // R-OPEN-PRS
        if old_remote_tip.is_some() {
            match pull_requests::find_pull_request(&bare, source.branch.as_str(), "open") {
                Ok(Some(pr)) => {
                    blockers.push(Blocker {
                        scope: "pull-request".to_owned(),
                        subject: repo_name.to_string(),
                        explanation: format!(
                            "Open PR #{} (URL: {}) targets old branch: {}. Close it first.",
                            pr.number, pr.url, source.branch
                        ),
                    });
                }
                Ok(None) => {}
                Err(e) => {
                    blockers.push(Blocker {
                        scope: "pull-request".to_owned(),
                        subject: repo_name.to_string(),
                        explanation: format!("Failed to check open PRs: {}", e),
                    });
                }
            }
        }

        repo_plans.push(RepoRenamePlan {
            repo: repo_name.clone(),
            old_worktree,
            new_worktree,
            old_branch: source.branch.clone(),
            new_branch: new_branch.clone(),
            old_remote: Some(hide_credentials(remote)),
            old_remote_tip,
        });
    }

    let (snapshot, snapshot_blocker) =
        super::snapshot::plan_move(layout, &crate::git::System, source, &new_name)?;
    blockers.extend(snapshot_blocker);

    let plan = RenamePlan {
        old_feature: source.clone(),
        new_name,
        new_branch,
        old_dir: layout.feature_dir(&source.name),
        new_dir,
        repos: repo_plans,
        snapshot,
    };

    Ok((plan, blockers))
}
