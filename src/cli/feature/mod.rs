use clap::Subcommand;

mod delivery;
mod execution;
mod lifecycle;
mod linear;
mod remote;

pub use delivery::FeatureDeliverArgs;
pub use execution::{
    ExecuteAcceptRevisionArgs, ExecuteCheckpointArgs, ExecuteCommand, ExecuteFinishArgs,
    ExecuteInterruptArgs, ExecutePauseArgs, ExecuteStartArgs, ExecuteStatusArgs,
};
pub use lifecycle::{
    FeatureCleanupArgs, FeatureCloseArgs, FeatureCreateArgs, FeatureDeleteArgs, FeatureDemoteArgs,
    FeatureIntegrateArgs, FeaturePromoteArgs, FeatureRebaseArgs, FeatureRenameArgs,
    FeatureReparentArgs, FeatureStatusArgs, FeatureViewArgs, FeatureWorkspaceArgs,
};
pub use linear::LinearCheckArgs;
pub use remote::{FeatureListArgs, FeaturePullArgs, FeaturePushArgs};

/// The `ivar feature` surface: one branch across the repos it has promoted.
#[derive(Debug, Subcommand)]
pub enum FeatureCommand {
    /// Create a feature: name, branch, no repos promoted yet. A subfeature
    /// is created with `--parent <feature>`, which derives its base from the
    /// parent's branch; `--via`/`--strategy` persist the feature's own
    /// integration-policy override. With `--issue`, the feature is planned in
    /// Linear and every gate compares its files with the issue.
    Create(FeatureCreateArgs),
    /// List features and how far each got; `--remote`, the features pushed
    /// to the hall remote.
    List(FeatureListArgs),
    /// Promote a repo onto a feature's branch and materialise its worktree.
    /// A branch that already exists is adopted as-is; one that does not is
    /// created off the repo's effective base.
    Promote(FeaturePromoteArgs),
    /// Remove a repo from a feature. Its worktree stays on disk unless
    /// `--remove-worktree` is passed.
    Demote(FeatureDemoteArgs),
    /// Show one feature in detail: every promoted repo and its state, and —
    /// with `--recursive` — its whole subtree's health.
    Status(FeatureStatusArgs),
    /// Integrate a child into its immediate parent, leaves first: each
    /// promoted repo's work lands on the parent's branch, durably and
    /// resumably. `--via`/`--strategy` override the resolved policy for the
    /// run; after the first receipt the policy is frozen.
    Integrate(FeatureIntegrateArgs),
    /// Move a still-pristine child under a different parent, updating its
    /// parent and derived base in one record write. Refused once any
    /// promotion, plan, execution, session, receipt, close record, or
    /// descendant exists.
    Reparent(FeatureReparentArgs),
    /// Rename a feature, its branch, or both — the one allowed identity
    /// transition. Every promoted repo's local branch and worktree, its
    /// remote branch when published, direct children, live sessions, and the
    /// feature directory all move together, durably and resumably: a
    /// mid-flight failure automatically reverses whatever already landed, and
    /// an interruption resumes on the next `ivar feature rename` invocation
    /// naming the same feature.
    Rename(FeatureRenameArgs),
    /// Manage a feature's Run Receipt lifecycle.
    #[command(subcommand)]
    Execute(ExecuteCommand),
    /// Preview, then push, a feature's promoted repos. `--preview` prints the
    /// side-effect-free summary (with its fingerprint) and pushes nothing;
    /// applying with `--fingerprint` is refused if the state has drifted.
    /// A branch whose base has moved is a blocker, found before anything is
    /// pushed. So is a branch that still carries the head of a merged pull
    /// request (`deliver.pr_already_merged`): delivering it would open a second
    /// PR re-sending the merged commits. A remote branch tip the local branch
    /// does not contain (a rebase, or a commit another tool pushed) is named
    /// in the preview and replaced with `--force-with-lease` over exactly that
    /// tip, once its fingerprint is approved.
    Deliver(FeatureDeliverArgs),
    /// Push a feature so another machine can pull it: every promoted repo's
    /// branch, then the feature's snapshot on `refs/ivar/features/<feature>`
    /// of the hall remote. Opens no pull request. Refused when a promoted
    /// worktree has uncommitted changes, or when the remote moved since this
    /// machine last pushed or pulled; `--force` replaces what the remote
    /// holds, leased on the remote tip read in this run (the tip this
    /// machine last saw).
    Push(FeaturePushArgs),
    /// Bring a feature here as the hall remote holds it: its working
    /// documents, approvals and Run Receipt, with every promoted repo on the
    /// pushed branch tip. Creates the feature when this machine does not
    /// have it. Refused when the feature here has changes that were never
    /// pushed (`--force` discards them), or when its parent is not here.
    /// Sessions never travel: an active run resumes with
    /// `ivar feature execute start --resume` from a session on this machine.
    Pull(FeaturePullArgs),
    /// Close a feature: stop its executor sessions, remove its execution
    /// state, and record the outcome on plan.md's frontmatter. Idempotent —
    /// closing an already-closed feature is a no-op.
    Close(FeatureCloseArgs),
    /// Delete a feature: its worktrees, its directory under `.ivar/`, and its
    /// plans. Refuses if anything under the feature directory is not
    /// removable, and preserves the feature record for retry if a teardown
    /// step fails.
    Delete(FeatureDeleteArgs),
    /// Rebase promoted repos' worktrees onto the remote tip of their base
    /// (`--offline`: the local ref); `--repo` selects repos. A dirty worktree
    /// is skipped; a conflict is aborted and reported, unless `--keep-conflicts`
    /// leaves it in progress to resolve and finish with `--continue` (or
    /// give up with `--abort`).
    Rebase(FeatureRebaseArgs),
    /// Open an interactive multi-shell view over the feature's promoted
    /// repos — one shell per repo, each running in its worktree.
    View(FeatureViewArgs),
    /// Delete features whose branches have been merged into their default
    /// branches.
    Prune,
    /// Authorize and perform a feature's local teardown. Once it has run,
    /// whether it removed the whole feature or only part of it, the documentation
    /// pages the cleanup record lists are committed as `docs(memory): Record the
    /// <feature> cleanup`, then every other pending hall change as
    /// `chore(hall): Sync pending hall changes`, and the branch is pushed.
    /// `auto_commit: false` in `ivar.json` turns all of that off and
    /// `auto_push: false` only the push. A hall sync that cannot finish is a
    /// warning and never changes the exit code.
    Cleanup(FeatureCleanupArgs),
    /// Generate a multi-root VSCode workspace (.code-workspace) for a feature,
    /// opening promoted repos writable and every context repo read-only.
    Workspace(FeatureWorkspaceArgs),
}
