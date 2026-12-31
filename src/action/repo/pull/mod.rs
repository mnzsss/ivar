//! `ivar repo pull` — refresh every registered repo's default branch.
//!
//! The valhalla **Pull** semantics: fetch-and-fast-forward of the read-only
//! default-branch worktree, for every registered repo — including ones
//! promoted in a feature. The fast-forward only ever advances the default
//! worktree; a feature worktree's branch is never touched, and advancing
//! default leaves every feature's merge-base unchanged.
//!
//! Best-effort: a repo whose remote is unreachable (or whose default branch
//! cannot fast-forward) is reported and skipped, never aborting the batch.
//! The run ends with a refreshed/failed/skipped summary, and any failure
//! exits `1` (through the [`Warning`] channel) rather than `2`.
//!
//! A skipped default branch — one that diverged and cannot fast-forward — is
//! `ivar` refusing to guess. `--diagnose` turns that refusal into a report
//! (read-only): the local-only and remote-only commits, so a human can tell a
//! branch that merely fell behind from one that genuinely diverged, and spot
//! local commits already re-landed upstream. The branch is never moved; the
//! reconciliation is left to the human, because only they know whether the
//! local commits are theirs.
//!
//! `--resolve` automates the one reconciliation that is provably safe: when
//! every local-only commit is a duplicate of work already in the remote
//! (same patch-id — re-landed as a squash, a rebase, or a cherry-pick), the
//! branch is reset to the remote tip and reported `Resolved`. Nothing local is
//! lost, because the content is upstream. It never touches a branch with
//! genuine local work or a dirty worktree — those are reported (with the
//! `--diagnose` detail, since resolve implies it) and left for the human.
//! Resolve implies `--diagnose`; `--diagnose` alone never moves a branch.
//!
//! Because every repo costs a network round trip, the run reports which one it
//! is on through [`Ctx::progress`] — one transient stderr line, erased before
//! the summary is written, absent under `--json` and off a terminal. The
//! granularity is per repo, not per phase inside [`refresh_default`]: the
//! fetch is the part that waits on a remote, and the two local steps around it
//! would flash past unread.
//!
//! A pull that moves a default branch's `HEAD` re-runs that repo's setup
//! script on the default worktree, ignoring the receipt: the script's content
//! is unchanged, but what it installs (a lockfile, say) may not be, and the
//! read-only worktree leaves no other way to bring it current. A setup failure
//! is reported on the repo and exits `1`; the refresh itself still stands.

pub(crate) mod diagnosis;
mod refresh;
mod render;

use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use crate::domain::name::{BranchName, RepoName};
use crate::error::{Failure, FixAction, Outcome, Report, Warning, WriteHuman};
use crate::git::{self, Divergence, Git, TargetState};
use crate::infra::fs;
use crate::infra::progress::Progress;
use crate::store::layout::Layout;
use crate::store::manifest::{Manifest, Repo};

use crate::action::Ctx;
use crate::action::sync::{Change, Entry};
use crate::action::{discover_hall, read_manifest};

pub(crate) use self::refresh::{lock_repo, refresh_all, refresh_default, refresh_worktree};

/// What `ivar repo pull` needs.
#[derive(Debug, Clone, Default)]
pub struct PullInput {
    /// The repo to refresh. `None` refreshes every repo in the manifest.
    pub repo: Option<String>,
    /// When a repo cannot fast-forward, report the divergence in detail
    /// (the local and remote commits each side has) instead of only the
    /// "skipped" line. Read-only — it never moves a ref or a branch.
    pub diagnose: bool,
    /// Automatically reconcile a diverged default branch when it is safe to:
    /// reset it to the remote tip when every local commit is a duplicate of
    /// work that already landed upstream (same patch-id). Never touches a
    /// branch with genuine local work — that is reported and left to the
    /// human. Implies [`Self::diagnose`] for the repos it cannot resolve.
    pub resolve: bool,
}

/// What happened to one repo's default branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PullStatus {
    /// Fetched and fast-forwarded.
    Refreshed,
    /// Fetched and found to have diverged, but every local commit was a
    /// duplicate of work already upstream, so the default branch was reset to
    /// the remote tip. No local work was lost.
    Resolved,
    /// The fetch failed — the remote is unreachable, or the repo was never
    /// materialised.
    Failed { reason: String },
    /// The fetch worked but the default branch cannot fast-forward.
    Skipped {
        reason: String,
        /// The local-vs-remote divergence, when the run asked for a
        /// diagnosis (`--diagnose`). Absent otherwise.
        #[serde(skip_serializing_if = "Option::is_none")]
        divergence: Option<Divergence>,
    },
}

/// One repo's place in a pull run.
#[derive(Debug, Clone, Serialize)]
pub struct RepoPull {
    /// The repo's name, as declared in `ivar.json`.
    pub repo: RepoName,
    /// What happened to its default branch.
    #[serde(flatten)]
    pub status: PullStatus,
    /// What happened to its setup script, when a script existed and HEAD moved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup: Option<Entry>,
}

/// What `ivar repo pull` did.
#[derive(Debug, Clone, Serialize)]
pub struct PullOutcome {
    /// The hall root this ran against.
    pub root: Utf8PathBuf,
    /// Every repo's status, in manifest order.
    pub repos: Vec<RepoPull>,
}

impl PullOutcome {
    /// How many repos ended in each [`PullStatus`] variant, as
    /// `(refreshed, resolved, failed, skipped)` — the counts the summary line
    /// prints.
    #[must_use]
    pub fn counts(&self) -> (usize, usize, usize, usize) {
        let mut refreshed = 0;
        let mut resolved = 0;
        let mut failed = 0;
        let mut skipped = 0;
        for repo in &self.repos {
            match &repo.status {
                PullStatus::Refreshed => refreshed += 1,
                PullStatus::Resolved => resolved += 1,
                PullStatus::Failed { .. } => failed += 1,
                PullStatus::Skipped { .. } => skipped += 1,
            }
        }
        (refreshed, resolved, failed, skipped)
    }
}

/// Refresh one repo — or all, when `input.repo` is `None`.
///
/// A repo whose fetch fails becomes `Failed` and a [`Warning`], one whose
/// default branch cannot fast-forward becomes `Skipped` and a [`Warning`],
/// and the rest still refresh — the best-effort discipline from
/// docs/architecture/seams.md, applied the way `sync` applies it.
pub fn pull(ctx: &Ctx, input: &PullInput) -> Outcome<PullOutcome> {
    let layout = discover_hall(ctx)?;
    let _repo_store = crate::action::repo::lock_store(&layout)?;
    let manifest = read_manifest(&layout)?;
    let git = git::System;

    let targets = resolve_targets(&manifest, input.repo.as_deref())?;

    let mut repos = Vec::new();
    let mut warnings = Vec::new();

    let total = targets.len();
    for (index, repo) in targets.iter().enumerate() {
        ctx.progress().step(&fetch_step(index, total, repo));
        let (status, setup) = refresh_default(&git, &layout, repo, input.diagnose, input.resolve);
        if let Some(Entry {
            change: Change::Failed,
            detail: Some(detail),
            ..
        }) = &setup
        {
            warnings.push(Warning::new(
                "repo.pull_setup_failed",
                repo.name().to_string(),
                detail.clone(),
            ));
        }
        if let PullStatus::Failed { reason } = &status {
            warnings.push(Warning::new(
                "repo.pull_failed",
                repo.name().to_string(),
                reason.clone(),
            ));
        } else if let PullStatus::Skipped { reason, .. } = &status {
            warnings.push(Warning::new(
                "repo.pull_skipped",
                repo.name().to_string(),
                reason.clone(),
            ));
        }
        repos.push(RepoPull {
            repo: repo.name().clone(),
            status,
            setup,
        });
    }
    ctx.progress().clear();

    Ok(Report::with_warnings(
        PullOutcome {
            root: layout.root().to_path_buf(),
            repos,
        },
        warnings,
    ))
}

/// The transient line announcing repo `index` (0-based) of `total`.
///
/// Shared between [`pull`] and [`refresh_all`] — the latter is the Smart
/// Fetch sweep `session::start` and `execute::tick` both call: three verbs
/// waiting on the same round trip say so the same way, and a change to the
/// wording is one edit.
fn fetch_step(index: usize, total: usize, repo: &Repo) -> String {
    format!(
        "[{}/{total}] {}: fetching {}…",
        index + 1,
        repo.name(),
        repo.default_branch()
    )
}

/// The repos to refresh: the one named, or every repo in the manifest.
///
/// A named repo that is not in the manifest is blocked with a fix action —
/// a typo should not silently refresh nothing.
fn resolve_targets<'a>(
    manifest: &'a Manifest,
    named: Option<&str>,
) -> Result<Vec<&'a Repo>, Failure> {
    match named {
        None => Ok(manifest.repos().iter().collect()),
        Some(raw) => {
            let name = RepoName::new(raw)?;
            manifest
                .repos()
                .iter()
                .find(|repo| repo.name() == &name)
                .map(|repo| vec![repo])
                .ok_or_else(|| {
                    Failure::blocked("repo.not_found", format!("`{name}` is not in ivar.json"))
                        .expected("a repo name declared in `ivar.json`")
                        .actual(format!("`{name}` does not appear in `repos`"))
                        .fix(FixAction::safe(
                            "repo.check_name",
                            "Check the repo name spelling, or run `ivar repo list`.",
                        ))
                })
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/repo/pull/mod.rs"]
mod tests;
