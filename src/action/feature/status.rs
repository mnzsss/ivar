//! `ivar feature status <feature>` — one feature in detail: every promoted
//! repo and how far its promotion got.

use std::io;

use camino::Utf8PathBuf;
use serde::Serialize;

use super::super::{discover_hall, read_manifest};
use super::attention::{Attention, attention};
use super::base;
use super::pull_requests::{MERGED, pull_request_state};
use super::relations::TreeEntry;
use crate::action::Ctx;
use crate::action::linear::{self, LinearSource};
#[cfg(test)]
use crate::domain::feature::Feature;
use crate::domain::feature::{ApprovalState, Gate, GateState, WorktreeState, effective_base};
use crate::domain::name::{BranchName, FeatureName, RepoName};
use crate::error::{Outcome, Report, Warning, WriteHuman};
use crate::git::{self, Git, TargetState};
use crate::store::layout::Layout;

/// One promoted repo's status within a feature.
#[derive(Debug, Clone, Serialize)]
pub struct RepoDetail {
    /// The repo's name.
    pub repo: RepoName,
    /// Absolute path of this repo's feature worktree.
    pub worktree: Utf8PathBuf,
    /// The recorded worktree state.
    pub state: WorktreeState,
    /// Whether the worktree actually exists on disk right now.
    pub worktree_present: bool,
    /// The effective base this promotion was cut from — `promote`'s recorded
    /// fact, or, for a promotion recorded before that field existed, what
    /// [`effective_base`] computes fresh. `None` only when the repo has left
    /// `ivar.json` and no base was ever recorded, so there is nothing to
    /// compute from.
    pub base: Option<BranchName>,
    /// Whether the recorded base disagrees with what the feature's current
    /// declaration would compute today — the case `promote`'s
    /// `feature.base_absent` warning covers, surfaced here where it does not
    /// scroll off screen.
    pub base_diverged: bool,
    /// Whether the approved plan's `repos:` leaves this repo out while its
    /// worktree carries no work, so the promotion looks like a stray.
    pub outside_plan: bool,
    /// The URL of the pull request opened or found for this repo's promotion,
    /// or from the integration receipt if already integrated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    /// The forge state of a root feature's delivered PR — `OPEN`, `MERGED`,
    /// `CLOSED` — asked of `gh` when status runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_state: Option<String>,
    /// Why the promotion's setup failed, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The command that retries a failed promotion or recreates a missing
    /// worktree. `None` for a ready promotion whose worktree is present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<String>,
}
/// What `ivar feature status` found.
#[derive(Debug, Clone, Serialize)]
pub struct StatusOutcome {
    /// The hall root this ran against.
    pub root: Utf8PathBuf,
    /// The feature.
    pub name: FeatureName,
    /// The branch every promoted repo's worktree is on.
    pub branch: String,
    /// Whether this feature is a subfeature of another feature.
    pub is_subfeature: bool,
    /// The parent feature, if this is a subfeature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<FeatureName>,
    /// Whether the feature's plan has been approved.
    pub plan_approved: bool,
    /// One entry per promoted repo, in name order.
    pub repos: Vec<RepoDetail>,
    /// The feature's whole subtree, in deterministic pre-order, when
    /// `--recursive` was passed: the feature at depth 0, then every
    /// descendant with its derived state, repos, and blockers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tree: Option<Vec<TreeEntry>>,
    /// What blocks the feature, who acts and the next action, when
    /// `--attention` was passed. Omitted otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attention: Option<Attention>,
    /// The Linear issue the feature is planned from; absent on disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linear: Option<LinearSource>,
}
impl WriteHuman for StatusOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(
            w,
            "Feature `{}` (branch: {}) in {}:",
            self.name, self.branch, self.root
        )?;
        if let Some(linear) = &self.linear {
            linear.write_human(w)?;
        }
        if self.repos.is_empty() {
            writeln!(w, "  no repos promoted")?;
        } else {
            let mut table = crate::infra::table::new(&["REPO", "STATE", "WORKTREE", "BASE", "PR"]);
            for detail in &self.repos {
                let present = if detail.worktree_present {
                    "present"
                } else {
                    "missing"
                };
                let pr = match (&detail.pr_url, &detail.pr_state) {
                    (Some(url), Some(state)) => format!("{url} ({})", state.to_lowercase()),
                    (Some(url), None) => url.clone(),
                    (None, _) => String::new(),
                };
                table.add_row(vec![
                    detail.repo.as_str(),
                    state_word(detail.state),
                    present,
                    &base_word(detail),
                    &pr,
                ]);
            }
            crate::infra::table::write(w, &table)?;
            for detail in &self.repos {
                if let Some(reason) = &detail.reason {
                    writeln!(w, "  {} reason: {reason}", detail.repo)?;
                }
                if let Some(retry) = &detail.retry {
                    writeln!(w, "  {} retry: {retry}", detail.repo)?;
                }
                if detail.outside_plan {
                    writeln!(
                        w,
                        "  {} outside plan: not in plan.md `repos:` and has no changes; remove it: ivar feature demote {} {} --remove-worktree",
                        detail.repo, self.name, detail.repo
                    )?;
                }
            }
        }
        if self.every_pr_merged() {
            writeln!(
                w,
                "  every pull request merged; close it: ivar feature close {} --outcome delivered",
                self.name
            )?;
        }
        if let Some(tree) = &self.tree {
            writeln!(w, "Subtree:")?;
            let depths: Vec<usize> = tree.iter().map(|entry| entry.depth).collect();
            let prefixes = super::tree::tree_prefixes(&depths);
            for (entry, prefix) in tree.iter().zip(prefixes) {
                let blockers = if entry.blockers.is_empty() {
                    String::new()
                } else {
                    format!("  blocked by: {}", entry.blockers.join(", "))
                };
                let run_str = match &entry.run {
                    Some(run) => match run.last_wave {
                        Some(wave) => format!("  run {} wave {}", run.status, wave),
                        None => format!("  run {}", run.status),
                    },
                    None => "  no run".to_owned(),
                };
                writeln!(
                    w,
                    "  {prefix}{}  state {}  plan {}  repos {}{run_str}  sessions {}{blockers}",
                    entry.feature,
                    entry.state,
                    entry.plan_gate,
                    entry.repos.len(),
                    entry.sessions.len(),
                )?;
            }
        }
        if let Some(attention) = &self.attention {
            attention.write_human(w)?;
        }
        Ok(())
    }
}

impl StatusOutcome {
    fn every_pr_merged(&self) -> bool {
        !self.repos.is_empty()
            && self
                .repos
                .iter()
                .all(|detail| detail.pr_state.as_deref() == Some(MERGED))
    }
}

fn base_word(detail: &RepoDetail) -> String {
    match &detail.base {
        Some(base) if detail.base_diverged => {
            format!("{base} (diverged from the feature's declared base)")
        }
        Some(base) => base.to_string(),
        None => "unknown".to_owned(),
    }
}

fn state_word(state: WorktreeState) -> &'static str {
    match state {
        WorktreeState::Pending => "pending",
        WorktreeState::Ready => "ready",
        WorktreeState::Failed => "failed",
    }
}

/// The repos the plan's `repos:` names; unreadable frontmatter becomes a
/// warning and an empty list, which disables the outside-plan check.
fn planned_repos(
    layout: &Layout,
    feature: &FeatureName,
    warnings: &mut Vec<Warning>,
) -> Vec<RepoName> {
    crate::action::plan::plan_declared_repos(layout, feature).unwrap_or_else(|failure| {
        warnings.push(Warning::new(
            "feature.plan_repos_unreadable",
            feature.as_str(),
            failure.what,
        ));
        Vec::new()
    })
}

/// A clean worktree with nothing beyond `base`. Anything git cannot answer
/// counts as work, so a stray is never reported on a guess.
fn carries_no_work(
    git: &impl Git,
    layout: &Layout,
    repo: &RepoName,
    branch: &BranchName,
    base: &BranchName,
) -> bool {
    matches!(
        git.worktree_dirty(&layout.repo_worktree(repo, branch)),
        Ok(false)
    ) && matches!(
        base::unmerged_commits(git, &layout.repo_bare(repo), base.as_str(), branch.as_str()),
        Ok(0)
    )
}

/// Show `input.feature` in detail.
///
/// `worktree_present` is a live probe — the record may say `Ready` while the
/// worktree was deleted behind `ivar`'s back, which is exactly the kind of
/// drift `doctor` exists to catch and this command exists to surface.
///
/// With `--recursive`, the outcome additionally carries the whole subtree in
/// deterministic pre-order, each entry with its derived state and blockers.
pub fn status(ctx: &Ctx, input: StatusInput) -> Outcome<StatusOutcome> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;
    let git = git::System;
    let name = FeatureName::new(input.feature)?;

    let feature = super::relations::read_feature(&layout, &name)?;

    let mut warnings = Vec::new();
    let planned_repos = planned_repos(&layout, &name, &mut warnings);

    let mut repos = Vec::new();
    for (repo, promotion) in &feature.promotions {
        let worktree = layout.repo_worktree(repo, &feature.branch);
        let present = matches!(
            git.target_state(&worktree).unwrap_or(TargetState::Absent),
            TargetState::Repository
        );

        let manifest_repo = manifest.repos().iter().find(|r| r.name() == repo);
        let (base, base_diverged) = match manifest_repo {
            Some(manifest_repo) => {
                let default_branch = manifest_repo.default_branch();
                let expected_now = effective_base(feature.base.as_ref(), default_branch);
                let diverged = promotion
                    .base
                    .as_ref()
                    .is_some_and(|recorded| recorded != &expected_now);
                (
                    Some(base::resolve(&feature, promotion, default_branch)),
                    diverged,
                )
            }
            None => (promotion.base.clone(), false),
        };

        let pr_url = promotion.pr_url.clone().or_else(|| {
            promotion
                .integration_receipt
                .as_ref()
                .and_then(|r| r.pr_url.clone())
        });

        // Only a root delivers its own PR; a child's PR belongs to integrate.
        let pr_state = match (&feature.parent, &promotion.pr_url) {
            (None, Some(url)) => match pull_request_state(&layout.repo_bare(repo), url) {
                Ok(state) => Some(state),
                Err(failure) => {
                    warnings.push(Warning::new(
                        "feature.pr_state_unknown",
                        repo.as_str(),
                        failure.what,
                    ));
                    None
                }
            },
            _ => None,
        };

        let outside_plan = present
            && !planned_repos.is_empty()
            && !planned_repos.contains(repo)
            && base
                .as_ref()
                .is_some_and(|base| carries_no_work(&git, &layout, repo, &feature.branch, base));

        let retry = (promotion.worktree == WorktreeState::Failed || !present)
            .then(|| format!("ivar feature promote {name} {repo}"));

        repos.push(RepoDetail {
            repo: repo.clone(),
            worktree,
            state: promotion.worktree,
            worktree_present: present,
            base,
            base_diverged,
            outside_plan,
            pr_url,
            pr_state,
            reason: promotion.reason.clone(),
            retry,
        });
    }
    repos.sort_by(|a, b| a.repo.cmp(&b.repo));

    let tree = if input.recursive {
        Some(super::relations::subtree_status(
            &git, &layout, &manifest, &name,
        )?)
    } else {
        None
    };

    let attention = if input.attention {
        Some(attention(&git, &layout, &manifest, &name)?)
    } else {
        None
    };

    Ok(Report::with_warnings(
        StatusOutcome {
            linear: linear::source(&layout, &name)?,
            plan_approved: plan_approved(&layout, &name)?,
            root: layout.root().to_path_buf(),
            name,
            branch: feature.branch.to_string(),
            is_subfeature: feature.parent.is_some(),
            parent: feature.parent,
            repos,
            tree,
            attention,
        },
        warnings,
    ))
}

fn plan_approved(layout: &Layout, name: &FeatureName) -> Result<bool, crate::error::Failure> {
    Ok(ApprovalState::read(layout, name)?
        .and_then(|s| s.state(Gate::Plan))
        .is_some_and(|state| state == GateState::Approved))
}

/// What `ivar feature status` needs.
#[derive(Debug, Clone)]
pub struct StatusInput {
    /// The feature's name.
    pub feature: String,
    /// Render the feature's whole subtree too.
    pub recursive: bool,
    /// Gather what blocks the feature, who must act and the next action.
    pub attention: bool,
}

#[cfg(test)]
#[path = "../../../tests/unit/action/feature/status.rs"]
mod tests;
