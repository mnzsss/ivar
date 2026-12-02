//! `ivar feature promote <repo>` — materialise a repo onto a feature branch.
//!
//! # The branch-from-base rule
//!
//! A feature's branch that does not yet exist is always created from the
//! **base** — the feature's declared `base` (or a `--base` override for this
//! one repo), and, absent either, the repo's `default_branch` from
//! `ivar.json`. Not from whatever the default worktree happens to be on:
//! `ivar.json` (or the feature's own declaration) is the one team-shared
//! statement of where a repo's work begins, so promotion never depends on the
//! local state of a worktree that a teammate may not have.
//!
//! The base is recorded on the promotion (`Promotion::base`) as a plain fact
//! about where the branch started, never re-derived by probing ancestry —
//! base is a statement about the future, not a measurement of the past. When
//! the declared base names a branch this repo does not have, promotion still
//! proceeds: it falls back to `default_branch`, records that as the fact, and
//! warns (`feature.base_absent`) naming the repo, the base that was asked
//! for, and the one that was used instead. A child with no `--base` whose
//! parent does not promote the repo first asks to promote the parent
//! (non-interactive runs refuse with `feature.parent_promotion_required`), so
//! the fallback applies only to an explicit base.
//!
//! # Adopting a branch that already exists
//!
//! The rule above says where a branch *starts*. It has nothing to say about a
//! branch that is already there, and promotion used to fail on one: it always
//! ran `git worktree add -b`, which refuses a name git already knows.
//!
//! That made three ordinary situations impossible. A teammate pushes a feature
//! branch and you promote the same feature. You delete a feature and recreate
//! it. You arrive at `ivar` with branches from whatever you used before. In
//! each, the branch is the work, and refusing to check it out is refusing the
//! work.
//!
//! So promotion looks first: a branch git already has is **adopted**, checked
//! out as-is with no rebase and no reset, and a branch it does not have is
//! created off `default_branch` as before. Adoption never moves a ref — the
//! commits on that branch are someone's work, and `promote` is not the verb
//! that rewrites it. `ivar feature rebase` is.
//!
//! A branch that exists only as `refs/remotes/origin/<branch>` is adopted too:
//! the local branch is created where the tracking ref points, with its
//! upstream set. Promote does not fetch, so a stale tracking ref is adopted as
//! it stands; `ivar repo pull` or a manual fetch refreshes it first.
//!
//! The setup script (if the repo has one) runs in the new worktree, exactly
//! as `sync` runs it in the default worktree — a fresh worktree shares
//! history but not untracked files, so `node_modules`/`.env` need booting.
//!
//! A script that fails does **not** fail the promotion, and for the same
//! reason `sync` treats its own setup failures as warnings: by the time the
//! script runs, the branch, the worktree and the promotion record are already
//! on disk. The repo *is* promoted. Raising here would exit non-zero over a
//! state that stands, and leave the record claiming `ready` for a worktree
//! that was never bootstrapped. Instead the promotion is recorded as
//! [`WorktreeState::Failed`] with its reason (the exit and the script's last
//! output line) and the failure is reported as the warning
//! `feature.setup_script_failed`. The script's output goes to
//! `.ivar/features/<feature>/setup-<repo>.log`, so a caller that closes its
//! end of a pipe cannot kill the script halfway.
//!
//! # Retrying
//!
//! Promoting a repo that is already promoted retries it when its record is
//! `failed` or its worktree is gone: a stale worktree registration is pruned,
//! the worktree is recreated (or adopted, when an interrupted promote left it
//! on disk), and the setup script runs again. A promotion that stands is
//! refused as `feature.already_promoted`.
//!
//! # Live sessions are repointed
//!
//! A session's View Dir links each repo once, when the session opens: the
//! feature worktree for a promoted repo, the read-only default-branch
//! worktree for every other. Promotion moves a repo across that line, so
//! every live session of the feature is re-materialised here — the same
//! idempotent step `session connect` runs.
//!
//! Without it the promotion is invisible to the session that asked for it:
//! the agent keeps editing through a symlink into the read-only default
//! worktree, whose write bits the kernel has cleared. Re-materialising one
//! session can fail without the promotion being wrong, so a session that
//! cannot be repointed warns (`session.not_repointed`) and the rest are
//! still repointed. A session whose agent is running warns
//! `session.restart_required`: its sandbox was fixed when the agent launched.

use std::io;

use camino::Utf8PathBuf;
use serde::Serialize;

use crate::domain::feature::{Feature, WorktreeState, effective_base};
use crate::domain::name::{BranchName, FeatureName, RepoName};
use crate::domain::session::SessionState;
use crate::error::{Failure, FixAction, Outcome, Report, Warning, WriteHuman};
use crate::git::{self, Git, TargetState};
use crate::infra::{fs, hash, proc};
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::setup_receipt::Receipt;

use super::super::{discover_hall, read_manifest};
use super::{mutation, parent_promotion, relations};
use crate::action::session::{lookup, view};
use crate::action::{Ctx, SETUP_INTERPRETER, worktree_env};

/// What `ivar feature promote` needs.
#[derive(Debug, Clone)]
pub struct PromoteInput {
    /// The feature's name.
    pub feature: String,
    /// The repo to promote onto the feature's branch.
    pub repo: String,
    /// Override the branch this promotion starts from, unvalidated. `None`
    /// falls back to the feature's declared base, then the repo's default
    /// branch — see [`crate::domain::feature::effective_base`].
    pub base: Option<String>,
}

/// The warning for adopting `origin/<branch>`: it is whatever the last fetch
/// left — promote does not fetch — so a branch deleted upstream and never
/// pruned looks the same as a live one.
fn unverified_remote_warning(
    origin: BranchOrigin,
    repo_name: &RepoName,
    feature: &Feature,
) -> Option<Warning> {
    (origin == BranchOrigin::Remote).then(|| {
        Warning::new(
            "feature.remote_branch_unverified",
            repo_name.as_str(),
            format!(
                "adopted `origin/{branch}` from the last fetch; it may have been deleted or \
                 moved upstream since — run `ivar repo pull` or fetch to check",
                branch = feature.branch,
            ),
        )
    })
}

/// Where the feature's branch comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchOrigin {
    /// A local branch already exists; adopted as-is.
    Local,
    /// Only `refs/remotes/origin/<branch>` exists; adopted as a local branch
    /// tracking it.
    Remote,
    /// Neither exists; cut from the base.
    Created,
}

/// What `ivar feature promote` did.
#[derive(Debug, Clone, Serialize)]
pub struct PromoteOutcome {
    /// The hall root this ran against.
    pub root: Utf8PathBuf,
    /// The feature the repo was promoted into.
    pub feature: FeatureName,
    /// The repo that was promoted.
    pub repo: RepoName,
    /// The branch the repo's worktree is now on.
    pub branch: String,
    /// Where the branch came from: created off the default branch, or
    /// adopted as-is. Reported because the two leave the worktree at very
    /// different commits, and only the user knows which one they meant.
    pub branch_origin: BranchOrigin,
    /// Whether the repo's setup script ran to a clean exit in the new
    /// worktree. `false` covers both "the repo has no script" and "the script
    /// failed" — the two are told apart by the `feature.setup_script_failed`
    /// warning, which only the second carries.
    pub setup_ran: bool,
}

impl WriteHuman for PromoteOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        let branch = match self.branch_origin {
            BranchOrigin::Remote => format!("adopted remote branch: origin/{}", self.branch),
            BranchOrigin::Local => format!("adopted existing branch: {}", self.branch),
            BranchOrigin::Created => format!("branch: {}", self.branch),
        };
        let setup = if self.setup_ran {
            ", setup script ran"
        } else {
            ""
        };
        writeln!(
            w,
            "Promoted `{}` onto feature `{}` ({branch}{setup})",
            self.repo, self.feature,
        )
    }
}

/// Promote `input.repo` onto `input.feature`'s branch.
///
/// Fails (`Blocked`) when the feature does not exist, when the repo is not in
/// `ivar.json`, or when the repo is already promoted — each names its way out.
/// Fails (`Failed`) when git cannot create the branch; the promotion record is
/// written **after** the worktree lands, so a failed promote leaves no
/// dangling "promoted" claim behind.
///
/// A failing setup script and a session that cannot be repointed are both
/// warnings, not failures — see the module doc.
pub fn promote(ctx: &Ctx, input: PromoteInput) -> Outcome<PromoteOutcome> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;
    let git = git::System;

    let feature_name = FeatureName::new(input.feature)?;
    let repo_name = RepoName::new(input.repo)?;

    let feature = Feature::read_or_not_found(&layout, &feature_name)?;
    let repo = find_manifest_repo(&manifest, &repo_name)?;

    let bare = layout.repo_bare(&repo_name);
    let worktree = layout.repo_worktree(&repo_name, &feature.branch);
    let worktree_present = git.target_state(&worktree)? == TargetState::Repository;
    let existing = feature.promotions.get(&repo_name).cloned();

    let mut warnings = Vec::new();
    match &existing {
        // A failed setup or a worktree gone from disk is retried by promoting
        // again; only a promotion that stands is refused.
        Some(promotion) if promotion.worktree != WorktreeState::Failed && worktree_present => {
            return Err(already_promoted(&repo_name, &feature_name));
        }
        Some(_) => {}
        // Promotion membership is a feature-wide fact: frozen by the first
        // integration receipt of any kind.
        None => mutation::ensure_structure_mutable(&layout, &feature)?,
    }

    if existing.is_none()
        && input.base.is_none()
        && let Some(parent_name) = feature.parent.clone()
    {
        let parent = relations::read_feature(&layout, &parent_name)?;
        if !parent.promotions.contains_key(&repo_name) {
            warnings.extend(parent_promotion::ensure(
                ctx,
                parent_promotion::Caller::Promote,
                &feature,
                &parent,
                &repo_name,
            )?);
        }
    }

    let default_branch = repo.default_branch();
    let base_override = input.base.map(BranchName::new).transpose()?;
    let declared_base = base_override.as_ref().or(feature.base.as_ref());
    let candidate_base = effective_base(declared_base, default_branch);

    ensure_repo_cloned(&git, &bare, &repo_name)?;

    if let Some(parent) = worktree.parent() {
        fs::ensure_dir(parent)?;
    }

    // Look before creating. `git worktree add -b` refuses a branch git already
    // knows, and that branch is usually the work the user is promoting *for* —
    // pushed by a teammate, left by a deleted-and-recreated feature, or carried
    // in from whatever they used before `ivar`.
    let existing_branches = git.list_branches(&bare)?;
    let origin = branch_origin(&git, &bare, &existing_branches, feature.branch.as_str())?;
    warnings.extend(unverified_remote_warning(origin, &repo_name, &feature));

    let base = match existing
        .as_ref()
        .and_then(|promotion| promotion.base.clone())
    {
        Some(recorded) => recorded,
        None => {
            let (base, base_warning) = resolve_base_and_warn(
                &existing_branches,
                declared_base,
                candidate_base,
                default_branch,
                &repo_name,
            );
            warnings.extend(base_warning);
            base
        }
    };

    // A worktree already on disk is one an interrupted promote created before
    // it could record the promotion; it is adopted as it stands.
    if !worktree_present {
        // `git worktree add` refuses a path git still registers after its
        // directory was deleted.
        git.prune_worktrees(&bare)?;
        setup_or_adopt_branch(&git, &bare, &worktree, &feature, origin, &base)?;
    }

    // Recorded before the setup script runs, so a script failure leaves the
    // record at `Failed` (retried by promoting again) rather than absent. The
    // script itself runs outside the feature lock: it can take minutes.
    let feature = record_ready(&layout, &feature_name, &repo_name, base)?;

    let (setup_ran, setup_failure) = run_setup_script(
        &git,
        &layout,
        &repo_name,
        &worktree,
        &feature.branch,
        &feature.name,
    )?;
    if let Some(SetupFailure { warning, reason }) = setup_failure {
        Feature::update(&layout, &feature_name, |stored| {
            if let Some(promotion) = stored.promotions.get_mut(&repo_name) {
                promotion.worktree = WorktreeState::Failed;
                promotion.reason = Some(reason);
            }
            Ok(())
        })?;
        warnings.push(warning);
    }

    // The repo has crossed from read-only to writable. Every session already
    // open on this feature still links the old side of that line.
    warnings.extend(repoint_live_sessions(&layout, &manifest, &feature)?);

    Ok(Report::with_warnings(
        PromoteOutcome {
            root: layout.root().to_path_buf(),
            feature: feature_name,
            repo: repo_name,
            branch: feature.branch.to_string(),
            branch_origin: origin,
            setup_ran,
        },
        warnings,
    ))
}

/// Record `repo` as promoted and ready on `base`, clearing any earlier
/// failure, and return the feature as written.
fn record_ready(
    layout: &Layout,
    feature: &FeatureName,
    repo: &RepoName,
    base: BranchName,
) -> Result<Feature, Failure> {
    Feature::update(layout, feature, |stored| {
        if !stored.promotions.contains_key(repo) {
            stored.promote(repo.clone());
        }
        if let Some(promotion) = stored.promotions.get_mut(repo) {
            promotion.base = Some(base);
            promotion.worktree = WorktreeState::Ready;
            promotion.reason = None;
        }
        Ok(stored.clone())
    })
}

fn find_manifest_repo<'a>(
    manifest: &'a Manifest,
    repo_name: &RepoName,
) -> Result<&'a crate::store::manifest::Repo, Failure> {
    manifest
        .repos()
        .iter()
        .find(|repo| repo.name() == repo_name)
        .ok_or_else(|| {
            Failure::blocked(
                "repo.not_in_manifest",
                format!("`{repo_name}` is not in ivar.json"),
            )
            .expected("a repo declared in the manifest")
            .actual(format!("`{repo_name}` does not appear in `repos`"))
            .fix(FixAction::safe(
                "repo.add_first",
                format!("Add `{repo_name}` with `ivar repo add {repo_name} <url>` first."),
            ))
        })
}

fn already_promoted(repo_name: &RepoName, feature_name: &FeatureName) -> Failure {
    Failure::blocked(
        "feature.already_promoted",
        format!("`{repo_name}` is already promoted into `{feature_name}`"),
    )
    .expected("a repo not yet promoted into this feature")
    .actual("this repo's promotion record already exists and its worktree is ready")
    .fix(FixAction::safe(
        "feature.demote_first",
        format!("Run `ivar feature demote {feature_name} {repo_name}` to remove it first."),
    ))
}

/// Promotion works on the bare clone `ivar sync` materialised; it never
/// clones on its own (that would be network access inside a local verb). A
/// missing clone is therefore a "sync first" refusal, not a raw git error
/// from the worktree-add below.
fn ensure_repo_cloned(
    git: &impl Git,
    bare: &camino::Utf8Path,
    repo_name: &RepoName,
) -> Result<(), Failure> {
    match git.target_state(bare)? {
        TargetState::Repository => Ok(()),
        TargetState::Occupied => Err(Failure::blocked(
            "repo.bare_not_cloned",
            format!("`{bare}` exists but is not a git repository"),
        )
        .expected("a bare clone, produced by `ivar sync`")
        .actual("a directory git does not recognise")
        .fix(FixAction::safe(
            "repo.sync_first",
            "Run `ivar sync` to rebuild what is missing under `.ivar/`.",
        ))),
        TargetState::Absent => Err(Failure::blocked(
            "repo.bare_not_cloned",
            format!("`{repo_name}` has no bare clone yet"),
        )
        .expected("the repo to have been cloned by `ivar sync`")
        .actual(format!("`{bare}` does not exist"))
        .fix(FixAction::safe(
            "repo.sync_first",
            "Run `ivar sync` to clone the repo, then promote again.",
        ))),
    }
}

/// The base is recorded as a fact about where the branch starts, never
/// re-derived by probing ancestry. When it was declared explicitly but names
/// a branch this repo does not have, promotion still proceeds — falling back
/// to `default_branch` and warning, rather than refusing — because the
/// declaration is usually right about *some* repo in the hall and simply does
/// not apply to this one.
fn resolve_base_and_warn(
    existing_branches: &[String],
    declared_base: Option<&BranchName>,
    candidate_base: BranchName,
    default_branch: &BranchName,
    repo_name: &RepoName,
) -> (BranchName, Option<Warning>) {
    if declared_base.is_some()
        && !existing_branches
            .iter()
            .any(|existing| existing == candidate_base.as_str())
    {
        let warning = Warning::new(
            "feature.base_absent",
            repo_name.as_str(),
            format!(
                "declared base `{candidate_base}` does not exist in `{repo_name}`; used `{default_branch}` instead"
            ),
        );
        (default_branch.clone(), Some(warning))
    } else {
        (candidate_base, None)
    }
}

/// Decide where `branch` comes from: a local branch, an `origin` tracking
/// ref, or nowhere (to be created).
fn branch_origin(
    git: &impl git::Git,
    bare: &camino::Utf8Path,
    local_branches: &[String],
    branch: &str,
) -> Result<BranchOrigin, git::Error> {
    if local_branches.iter().any(|existing| existing == branch) {
        return Ok(BranchOrigin::Local);
    }
    if git
        .list_origin_branches(bare)?
        .iter()
        .any(|remote| remote == branch)
    {
        return Ok(BranchOrigin::Remote);
    }
    Ok(BranchOrigin::Created)
}

/// Check out `feature.branch` in `worktree` — adopted as-is when it already
/// exists (locally or as an `origin` tracking ref), or created off `base`
/// otherwise.
fn setup_or_adopt_branch(
    git: &impl git::Git,
    bare: &camino::Utf8Path,
    worktree: &camino::Utf8Path,
    feature: &Feature,
    origin: BranchOrigin,
    base: &BranchName,
) -> Result<(), Failure> {
    match origin {
        // Checked out as-is. No rebase, no reset: those commits are someone's
        // work, and `ivar feature rebase` is the verb that moves them.
        BranchOrigin::Local => git.add_worktree(bare, worktree, feature.branch.as_str())?,
        BranchOrigin::Remote => {
            git.add_worktree_tracking_origin(bare, feature.branch.as_str(), worktree)?;
        }
        BranchOrigin::Created => {
            git.create_branch_and_worktree(bare, feature.branch.as_str(), base.as_str(), worktree)?;
        }
    }
    Ok(())
}

/// A setup script that did not exit cleanly: the warning to report, and the
/// reason to record on the promotion.
struct SetupFailure {
    warning: Warning,
    reason: String,
}

/// Run the repo's setup script in the feature worktree, if there is one.
///
/// Returns whether the script ran cleanly, and what to report when it did
/// not. `(false, None)` means the repo has no script. Output goes to
/// `.ivar/features/<feature>/setup-<repo>.log`, never the caller's stdout —
/// see [`proc::to_log`].
///
/// A non-zero exit is data, not an error: the caller records
/// [`WorktreeState::Failed`] and reports the warning. Only the steps that must
/// succeed for the answer to mean anything — hashing the script, spawning it,
/// writing the receipt — still raise.
fn run_setup_script(
    git: &impl git::Git,
    layout: &Layout,
    repo: &RepoName,
    worktree: &camino::Utf8Path,
    branch: &BranchName,
    feature: &FeatureName,
) -> Result<(bool, Option<SetupFailure>), Failure> {
    let script = layout.setup_script(repo);
    if !fs::is_file(&script)? {
        return Ok((false, None));
    }

    let fingerprint = hash::file(&script)?;
    let git_dir = git.worktree_git_dir(worktree)?;
    let receipt = Receipt::read(&git_dir);

    // A fresh feature worktree has no receipt, so the script always runs on
    // first promote. Only skip when a receipt says this exact content already
    // ran here — impossible on a brand-new worktree, but `force`-style
    // re-promotes after a demote would hit it.
    if !Receipt::should_run(receipt.as_ref(), &fingerprint, false) {
        return Ok((true, None));
    }

    let log = layout
        .feature_dir(feature)
        .join(format!("setup-{repo}.log"));
    let code = proc::to_log(
        &setup_command(layout, repo, worktree, &script, branch, feature),
        &log,
    )?;
    Receipt::write(&git_dir, &Receipt::of_run(&fingerprint, code))?;

    if code != Some(0) {
        let ended = match code {
            Some(code) => format!("exit {code}"),
            None => "killed by a signal".to_owned(),
        };
        let reason = match proc::last_log_line(&log) {
            Some(line) => format!("setup script failed ({ended}): {line}"),
            None => format!("setup script failed ({ended})"),
        };
        let warning = Warning::new(
            "feature.setup_script_failed",
            repo.as_str(),
            format!(
                "{reason}; `{repo}` is promoted but its worktree at `{worktree}` is not \
                 bootstrapped — read `{log}`, fix the cause, then retry with \
                 `ivar feature promote {feature} {repo}`"
            ),
        );
        return Ok((false, Some(SetupFailure { warning, reason })));
    }

    Ok((true, None))
}

/// Re-materialise every live session of `feature`, so a session that opened
/// before this promotion sees the feature worktree instead of the read-only
/// default-branch one.
///
/// This is the same idempotent step `session connect` runs, against each
/// session's **own** provider — a session opened under OpenCode is
/// re-materialised as an OpenCode session, never as the hall's default.
///
/// A session that cannot be re-materialised is reported and skipped: the
/// branch, the worktree and the promotion record are already on disk, so
/// failing the promotion over one session's view dir would be the larger lie.
fn repoint_live_sessions(
    layout: &Layout,
    manifest: &Manifest,
    feature: &Feature,
) -> Result<Vec<Warning>, Failure> {
    let mut warnings = Vec::new();
    for session in lookup::list_feature(layout, &feature.name)? {
        let provider = session
            .state
            .as_ref()
            .map(SessionState::provider)
            .unwrap_or_else(|| manifest.providers().default_provider());
        // Landlock rules are fixed when the agent launches and can only
        // narrow, so a running agent cannot gain write access to the new
        // worktree however its view dir is relinked.
        let binary = crate::providers::launch_contract(provider).binary;
        if proc::is_program_running_in(&session.view_dir, binary) {
            warnings.push(Warning::new(
                "session.restart_required",
                session.id.to_string(),
                format!(
                    "this session's agent is running under a sandbox fixed at launch and cannot \
                     write to the newly promoted worktree; restart it with \
                     `ivar session start {} --resume`",
                    feature.name
                ),
            ));
        }
        match view::materialise(layout, manifest, Some(feature), provider, &session.view_dir) {
            Ok(report) => warnings.extend(report.warnings),
            Err(failure) => warnings.push(Warning::new(
                "session.not_repointed",
                session.id.to_string(),
                format!(
                    "could not re-materialise this session's view dir ({}); reconnect it with \
                     `ivar session connect {}`",
                    failure.what, session.id
                ),
            )),
        }
    }
    Ok(warnings)
}

/// The setup script's invocation, carrying the `IVAR_*` environment contract
/// from ARCHITECTURE.md. `IVAR_WORKTREE_KIND` is `feature` here, unlike
/// `sync`'s `default` — that is how a script knows which kind of checkout it
/// is bootstrapping.
fn setup_command(
    layout: &Layout,
    repo: &RepoName,
    worktree: &camino::Utf8Path,
    script: &camino::Utf8Path,
    branch: &BranchName,
    feature: &FeatureName,
) -> proc::Command {
    worktree_env(
        proc::Command::new(SETUP_INTERPRETER)
            .arg(script.as_str())
            .cwd(worktree),
        layout,
        repo.as_str(),
        branch.as_str(),
        worktree,
    )
    .env("IVAR_WORKTREE_KIND", "feature")
    // Set here and nowhere else in this file's sibling path: `sync` runs
    // the same script against the default worktree, where there is no
    // feature to name. `IVAR_WORKTREE_KIND` is what a script branches on
    // to know whether this is set.
    .env("IVAR_FEATURE", feature.as_str())
}

#[cfg(test)]
#[path = "../../../tests/unit/action/feature/promote.rs"]
mod tests;
