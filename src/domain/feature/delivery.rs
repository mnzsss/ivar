//! The delivery surface: the `Guard` checks on a feature's approvals,
//! the side-effect-free `DeliveryPreview` / `DeliveryRepo` / `DeliveryAction`
//! summary `feature deliver --preview` produces, and the verdict on whether a
//! repo's base still supports delivering onto it.
//!
//! Pure data and pure classification, no I/O — building a preview reads the
//! world, and so does gathering the facts [`DeliveryRepo::check_base`]
//! classifies, but neither this module nor that method ever performs a read
//! itself.

use serde::{Deserialize, Serialize};

use super::super::name::{BranchName, FeatureName, RepoName};
use super::approval::GateState;
use super::integration::FeatureIntegrationState;
use crate::error::{Failure, FixAction};

/// One named guard check on a feature's approval state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Guard {
    /// The guard's name — what it checks, e.g. `tests_pass`.
    pub name: String,
    /// Whether the check passed.
    pub passed: bool,
}

/// What mode delivery runs in: pushing feature branches or landing onto default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryMode {
    /// Today's behaviour: push feature branches to the remote.
    #[default]
    Push,
    /// Fast-forward merge feature branches into default branches locally, then push.
    Land,
}

/// The side-effect-free summary of a feature's pending delivery actions.
///
/// Produced by `ivar feature deliver --preview` and re-produced by apply mode,
/// where [`Self::fingerprint`] is the gate: apply recomputes the fingerprint
/// from the current state and refuses when it differs from the one the preview
/// printed — the human approved *that* state, and anything else has drifted.
///
/// Pure data: building it reads the world, but this value itself is what the
/// preview prints and what apply gates on. `fingerprint` is computed over the
/// rest of this value (see `action/feature/deliver.rs`), so it is never
/// part of its own digest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryPreview {
    /// The feature being delivered.
    pub feature: FeatureName,
    /// What mode this delivery preview was generated for.
    #[serde(default)]
    pub mode: DeliveryMode,
    /// The state of the feature's [`Gate::Plan`] — the gate delivery is
    /// conditioned on. Read from the approvals artifact, never stored on the
    /// feature: there is no lifecycle field to fall out of step with it.
    ///
    /// `--preview` reports it and refuses nothing; apply refuses anything but
    /// [`GateState::Approved`]. It is part of the fingerprinted summary, so
    /// crossing the gate after a preview reads as drift, exactly like a new
    /// commit would.
    pub plan_gate: GateState,
    /// The effective identity of the plan on disk — the normalized `plan.md`
    /// together with its `tasks/*.md` packets — or `null` when the feature
    /// has no `plan.md`. Fingerprinted, so editing a packet and approving the
    /// plan again reads as drift.
    #[serde(default)]
    pub plan_identity: Option<String>,
    /// One entry per promoted repo, in push order.
    pub repos: Vec<DeliveryRepo>,
    /// The descendants that block this root's delivery — active, failed,
    /// stale, or unintegrated, at any depth. Empty for a healthy root; a
    /// child's delivery is refused outright, never reported here. Part of the
    /// fingerprinted summary, so a descendant crossing a gate after the
    /// preview reads as drift.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tree_blockers: Vec<DeliveryTreeBlocker>,
    /// Whether the feature's memory was reviewed (`memory.reviewed`) before
    /// delivery. Fingerprinted, so a review recorded after the preview reads
    /// as drift; apply refuses `Missing`.
    #[serde(default)]
    pub memory_review: MemoryReviewGate,
    /// What the root feature's most recent run says about delivering. The id,
    /// gate and reasons are fingerprinted (the reasons carry the status, the
    /// plan link, the report's consistency and the repo coverage, and never a
    /// timestamp, a path, a summary or provider data), so a new run, a changed
    /// status or a changed head reads as drift.
    #[serde(default)]
    pub run: DeliveryRun,
    /// The cross-repo contracts (`ivar.contracts.json`) this feature's diff
    /// triggers, in ascending id order. Empty when the hall declares none or
    /// none is triggered. Fingerprinted, so a changed contract file, decision,
    /// script or participant revision reads as drift.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contracts: Vec<super::super::contract::DeliveryContract>,
    /// Composite gate for apply: `<preview_hash>.<options_hash>`. The preview
    /// hash covers this summary; the options hash covers the flags typed
    /// (`--name`, `--body`, `--draft`, `--repo`, `--only`, `--land`), so apply
    /// can tell changed options from drifted state.
    pub fingerprint: String,
}

/// Whether a feature's memory review is recorded, as delivery sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryReviewGate {
    Reviewed,
    #[default]
    Missing,
}

/// How the root feature's current run bears on delivering it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunGate {
    /// The feature has never had a run: the earlier flow, said explicitly.
    #[default]
    Absent,
    /// A run is in flight, blocked, paused or diverged. Blocks every mode.
    Active,
    /// The run failed, or reported success its own report contradicts.
    Failed,
    /// The run is not current proof: another plan, head or participant, or it
    /// was interrupted or imported from a legacy board. A warning, never
    /// validation.
    Stale,
    /// The run succeeded, coherently, for this plan and these heads.
    Coherent,
    /// The run cannot be read, is from a future version or names another
    /// feature. Refused, never read as absence.
    Unreadable,
}

/// The run evidence delivery was previewed against.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryRun {
    /// The most recent run's id, or `null` when there is none.
    #[serde(default)]
    pub id: Option<String>,
    /// How that run bears on delivery.
    #[serde(default)]
    pub gate: RunGate,
    /// Why, one stable sentence each.
    #[serde(default)]
    pub reasons: Vec<String>,
}

/// One descendant that blocks a root's delivery.
///
/// Abandoned descendants do not block and are not listed; a descendant
/// *beneath* an abandoned node still is, and still blocks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryTreeBlocker {
    /// The blocking descendant.
    pub feature: FeatureName,
    /// Its depth in the tree.
    pub depth: usize,
    /// Its derived integration state.
    pub state: FeatureIntegrationState,
    /// Why it blocks — one sentence.
    pub reason: String,
}

/// What delivering one promoted repo will do (or did), as far as the preview
/// can know without touching the remote.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryRepo {
    /// The repo's name, as declared in `ivar.json`.
    pub repo: RepoName,
    /// The feature branch this repo's worktree is on.
    pub local_branch: BranchName,
    /// The full commit SHA `refs/heads/<local_branch>` points at, or `null`
    /// when the branch does not exist. Fingerprinted: an amend that keeps the
    /// commit count still changes it.
    #[serde(default)]
    pub source_sha: Option<String>,
    /// Fingerprint of the repo's configured checks, in order (the empty list
    /// included). Fingerprinted, so editing the checks in `ivar.json` reads as
    /// drift. A preview stored before this field existed deserialises to an
    /// empty string, which no real fingerprint equals (even an empty check
    /// list hashes to a non-empty value), so an old preview always reads as
    /// drift and is re-previewed rather than applied.
    #[serde(default)]
    pub checks_fingerprint: String,
    /// The remote the branch is pushed to — the repo's `url` from the
    /// manifest.
    pub remote: String,
    /// The repo's `ref_prefix` from `ivar.json` — `repos/<name>/` for a repo
    /// stored inside the hall's own remote. Every branch this repo has on
    /// the remote lives under it; see [`Self::remote_branch`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ref_prefix: Option<String>,
    /// The refspec the push uses,
    /// `local_branch:refs/heads/<ref_prefix>local_branch`.
    pub push_refspec: String,
    /// What delivering this repo means — create a new pull request, update an
    /// existing one, or push only (the branch already exists on the remote but
    /// has no PR).
    pub action: DeliveryAction,
    /// The branch this feature's work started from — this repo's effective
    /// base, per [`super::effective_base`] and what `promote` recorded.
    pub base_branch: BranchName,
    /// Repos that must be delivered before this one. `ivar`'s feature model
    /// declares no cross-repo dependencies, so this is empty for every repo;
    /// the ordering machinery that consumes it exists for when it is not.
    pub dependencies: Vec<RepoName>,
    /// Everything that refuses this repo's delivery: a dirty worktree, a
    /// branch never materialised, and in land mode whatever stops the
    /// fast-forward. Apply refuses while any is present.
    pub blockers: Vec<String>,
    /// The work this delivery carries to the remote — commits not pushed yet,
    /// or not confirmed pushed. What deliver is for, so never a blocker.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending: Vec<String>,
    /// The created or updated PR URL, recorded after apply. Present only when
    /// the action was [`DeliveryAction::NewPr`] or
    /// [`DeliveryAction::UpdatePr`] and the PR step succeeded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    /// The default branch of the repository, populated in land mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<BranchName>,
    /// Whether the default branch can fast-forward to the feature branch tip,
    /// populated in land mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ff_possible: Option<bool>,
    /// The remote default branch tip commit SHA observed during preview, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_default_tip: Option<String>,
    /// The remote branch tip the push will replace, observed during preview in
    /// push mode when that tip is not an ancestor of the local branch (a
    /// rebased branch, or a commit another tool pushed). Apply pushes with a
    /// lease on exactly this tip, so approving the fingerprint approves the
    /// force-push.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces_remote_tip: Option<String>,
    /// The supplied pull request title, if any.
    #[serde(default)]
    pub pr_title: Option<String>,
    /// The supplied pull request body, if any.
    #[serde(default)]
    pub pr_body: Option<String>,
    /// How the remote PR should be drafted, if at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<DraftAction>,
    /// The already-merged pull request this branch still carries the head of.
    /// Present only when delivering would re-send squashed work as a second
    /// PR. Its blocker text is also listed in [`Self::blockers`]; this is the
    /// typed fact apply refuses on with its own code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_pr: Option<MergedPr>,
}

/// A merged pull request whose head is an ancestor of a delivered branch —
/// the branch was already merged once and has grown since. Opening a new PR
/// would re-send the commits the merge already put on the default branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergedPr {
    /// The host-assigned PR number.
    pub number: u64,
    /// The commit the merge produced, when the forge reported it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_commit: Option<String>,
}

impl MergedPr {
    /// The code of the refusal, in the blocker text and on the apply failure.
    pub const CODE: &'static str = "deliver.pr_already_merged";

    fn merge_commit_text(&self) -> String {
        self.merge_commit.as_deref().map_or_else(
            || "merge commit unknown".to_owned(),
            |sha| format!("merge commit {sha}"),
        )
    }

    /// The preview blocker. Part of the fingerprint, so it holds only facts
    /// that are stable between the preview and apply — never a network error.
    #[must_use]
    pub fn blocker(&self, branch: &BranchName, default_branch: &BranchName) -> String {
        format!(
            "{}: PR #{} for `{branch}` is already merged ({}) and this branch still carries its head; delivering would open a second PR re-sending the merged commits — start a new feature from `{default_branch}` with only the new commit, or run `ivar feature rebase <feature>`, or deliver without this repo (`--only`)",
            Self::CODE,
            self.number,
            self.merge_commit_text(),
        )
    }

    /// The refusal apply returns for this repo.
    #[must_use]
    pub fn failure(
        &self,
        feature: &FeatureName,
        repo: &RepoName,
        branch: &BranchName,
        default_branch: &BranchName,
    ) -> Failure {
        Failure::blocked(
            Self::CODE,
            format!(
                "`{repo}`'s branch `{branch}` already shipped in PR #{}",
                self.number
            ),
        )
        .expected("a branch with no already-merged PR head in its history, or a repo left out of the delivery")
        .actual(format!(
            "PR #{} ({}) is merged and its head is in `{branch}`; a new PR would re-send those commits",
            self.number,
            self.merge_commit_text(),
        ))
        .fix(FixAction::unsafe_(
            "deliver.new_feature_from_default",
            format!(
                "Create a new feature from `{default_branch}` and carry over only the commits made after PR #{} merged."
                , self.number
            ),
        ))
        .fix(FixAction::unsafe_(
            "deliver.rebase_merged_branch",
            format!(
                "Run `ivar feature rebase {feature} --repo {repo}` — after a squash merge it re-applies the already-merged commits, so check the result before delivering."
            ),
        ))
        .fix(FixAction::safe(
            "deliver.only_without_repo",
            format!("Preview `ivar feature deliver {feature} --only <repo>` naming the other repos, leaving `{repo}` out."),
        ))
    }
}

/// The remote draft transition attached to a `DeliveryRepo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftAction {
    /// Create a new PR as a draft.
    CreateAsDraft,
    /// Convert an existing ready PR to a draft.
    ConvertToDraft,
}

/// What a delivery action is across a feature's promoted repositories.
///
/// `ivar` opens pull requests through `gh` when a repo's delivery action calls
/// for one, pushes directly when only a push is requested, and lands locally
/// onto default branches when requested. These variants form the complete
/// model; adding a new variant is a deliberate model change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryAction {
    /// Open a new pull request for this branch.
    NewPr,
    /// Update an existing pull request for this branch.
    UpdatePr,
    /// Just push the branch to the remote.
    PushOnly,
    /// Merge this repo's feature branch into its default branch, fast-forward
    /// only, then push the default.
    LandOnDefault,
}

/// Whether a repo's declared base still supports delivering onto it.
///
/// Computed from facts the caller has already gathered from git — this type
/// never reaches for git itself. [`classify_base`] is the pure function that
/// builds one; [`DeliveryRepo::check_base`] is the boundary `action` calls
/// through, so a caller outside this module never needs to name the variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BaseVerdict {
    /// The base is present on the remote, and this repo's branch is still
    /// built on it. Delivery proceeds.
    Ok,
    /// The base is gone from the remote, and locally it looks merged into
    /// the repo's default branch — it was delivered, and its own PR's merge
    /// deleted it.
    BaseMergedAndDeleted,
    /// The base is gone from the remote, and nothing confirms it was ever
    /// merged — it looks like it was never delivered.
    BaseNeverDelivered,
    /// The remote did not answer whether the base exists. The question is
    /// unanswered, never "absent" — those are different facts and call for
    /// different fixes.
    BaseUnconfirmed,
    /// The base exists, but this repo's branch is no longer built on its
    /// current tip — the base moved on without a rebase.
    BaseMoved,
}

/// Classify a base from facts the caller already gathered.
///
/// `remote_tip` is `remote_branch_tip(base)`'s result, with the network error
/// collapsed to `Err(())` — the caller knows *why* the remote did not
/// answer, and this classification only needs *that* it did not.
///
/// `secondary` is one `is_ancestor` call, whichever `remote_tip` calls for:
/// against the repo's default branch when the base is absent (was it merged
/// before its ref was deleted?), or against this repo's own branch when the
/// base is present (does the branch still build on it?). Its error case
/// (a local ref genuinely missing) reads the same as "no" — refusing is
/// always the safe default when the question cannot be answered.
fn classify_base(
    remote_tip: &Result<Option<String>, ()>,
    secondary: Result<bool, ()>,
) -> BaseVerdict {
    match remote_tip {
        Err(()) => BaseVerdict::BaseUnconfirmed,
        Ok(None) => match secondary {
            Ok(true) => BaseVerdict::BaseMergedAndDeleted,
            _ => BaseVerdict::BaseNeverDelivered,
        },
        Ok(Some(_)) => match secondary {
            Ok(true) => BaseVerdict::Ok,
            _ => BaseVerdict::BaseMoved,
        },
    }
}

impl BaseVerdict {
    /// The refusal this verdict delivers, or `None` when delivery may
    /// proceed. `repo` and `base` name what refused; `default_branch` only
    /// matters for the merged-and-deleted fix hint.
    fn into_failure(
        self,
        feature: &FeatureName,
        repo: &RepoName,
        base: &BranchName,
        default_branch: &BranchName,
    ) -> Option<Failure> {
        let (code, what, fix_code, fix_what) = match self {
            BaseVerdict::Ok => return None,
            BaseVerdict::BaseMergedAndDeleted => (
                "feature.base_merged_and_deleted",
                format!(
                    "`{repo}`'s base `{base}` is gone from the remote, and looks merged into `{default_branch}`"
                ),
                "feature.rebase_onto_default",
                format!(
                    "Run `ivar feature rebase <feature> --onto {default_branch}` — `{base}` shipped, so this feature's base collapses onto `{default_branch}`."
                ),
            ),
            BaseVerdict::BaseNeverDelivered => (
                "feature.base_never_delivered",
                format!(
                    "`{repo}`'s base `{base}` is gone from the remote, and nothing confirms it was ever delivered"
                ),
                "feature.deliver_parent_first",
                format!("Deliver the feature that owns `{base}` first, then deliver this one."),
            ),
            BaseVerdict::BaseUnconfirmed => (
                "feature.base_unconfirmed",
                format!(
                    "`{repo}`'s base `{base}` could not be confirmed on the remote — the remote did not answer"
                ),
                "feature.retry_deliver",
                "The remote did not answer; retry the delivery.".to_owned(),
            ),
            BaseVerdict::BaseMoved => (
                "feature.base_moved",
                format!("`{repo}`'s branch is no longer built on `{base}`'s current tip"),
                "feature.rebase_feature",
                format!(
                    "Run `ivar feature rebase {feature} --repo {repo}` to bring the branch back onto its base."
                ),
            ),
        };
        Some(Failure::blocked(code, what).fix(FixAction::unsafe_(fix_code, fix_what)))
    }
}

impl DeliveryRepo {
    /// Refuse delivering this repo when its base no longer supports it, or
    /// `None` when it does.
    ///
    /// `remote_tip` and `secondary` are facts the caller already gathered —
    /// see [`classify_base`] for what each means and which one to compute.
    /// `default_branch` is the repo's own default branch, from `ivar.json`,
    /// used only to word the merged-and-deleted fix hint.
    ///
    /// The preview lists this refusal as a [`Self::blockers`] entry, so apply
    /// refuses before pushing anything; apply asks again for the window
    /// between the preview and itself, and then refuses the PR alone.
    #[must_use]
    pub fn check_base(
        &self,
        feature: &FeatureName,
        remote_tip: &Result<Option<String>, ()>,
        secondary: Result<bool, ()>,
        default_branch: &BranchName,
    ) -> Option<Failure> {
        classify_base(remote_tip, secondary).into_failure(
            feature,
            &self.repo,
            &self.base_branch,
            default_branch,
        )
    }

    /// `branch` as the remote names it: `<ref_prefix><branch>`, or `branch`
    /// itself for a repo without a prefix. The push itself is mapped the
    /// same way by `git::exec::push` from the bare's `ivar.refprefix`; this
    /// is what every human-facing line uses so the two agree.
    #[must_use]
    pub fn remote_branch(&self, branch: &str) -> String {
        format!("{}{branch}", self.ref_prefix.as_deref().unwrap_or_default())
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/feature/delivery.rs"]
mod tests;
