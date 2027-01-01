use super::*;

/// The files and directories of a feature dir that travel between machines
/// in its snapshot, relative to `.ivar/features/<feature>/`. Anything not
/// listed (`sessions/`, `integration/`, locks, logs, the `.code-workspace`
/// file, `remote.json`, `.pull-staging/`) stays on this machine: a snapshot
/// is built from this list and nothing else.
pub const PORTABLE_PATHS: &[&str] = &[
    "feature.json",
    "discovery.md",
    "requirements.md",
    "analysis.md",
    "plan.md",
    "tasks",
    "planning/approvals.json",
    "planning/linear.json",
    "execution",
    "review/comments.json",
];

impl Layout {
    /// `<hall>/ivar.json` — the manifest. Committed, and outside `.ivar/` on
    /// purpose: it is the identity file and has to be visible in review.
    #[must_use]
    pub fn manifest(&self) -> Utf8PathBuf {
        self.root.join(MANIFEST_FILE_NAME)
    }

    /// `<hall>/.ivar/state.json` — local hall state. Gitignored.
    #[must_use]
    pub fn state(&self) -> Utf8PathBuf {
        self.ivar_dir().join("state.json")
    }

    /// `<hall>/.ivar/feedback/` — local feedback reports and proposals.
    #[must_use]
    pub fn feedback_dir(&self) -> Utf8PathBuf {
        self.ivar_dir().join("feedback")
    }

    /// `<hall>/.ivar/feedback/<id>.md` — a specific feedback report or proposal.
    #[must_use]
    pub fn feedback_doc(&self, id: &str) -> Utf8PathBuf {
        self.feedback_dir().join(format!("{id}.md"))
    }

    /// `<hall>/.ivar/context/graph-hint/` — one empty file per agent that needs
    /// no graph hint, for agents outside any session. A session keeps its own
    /// under its view dir. Local, ignored by the `.ivar/*` line.
    #[must_use]
    pub fn graph_hint_dir(&self) -> Utf8PathBuf {
        self.ivar_dir().join("context").join("graph-hint")
    }

    /// Local preference delivery state for agents outside an ivar session.
    #[must_use]
    pub fn preference_state_dir(&self) -> Utf8PathBuf {
        self.ivar_dir().join("context").join("preferences")
    }

    /// `<hall>/.ivar/locks/repos/<repo>.lock` — held while the default
    /// worktree of `repo` is fetched and fast-forwarded. Outside
    /// [`Self::repo_dir`] on purpose: that directory is writable in a
    /// sandboxed session, and the lock must not be.
    #[must_use]
    pub fn repo_refresh_lock(&self, repo: &RepoName) -> Utf8PathBuf {
        self.ivar_dir()
            .join("locks/repos")
            .join(format!("{}.lock", repo.as_str()))
    }

    /// `<hall>/.ivar/repos/<repo>/.bare/` — the bare clone every checkout of
    /// `repo` is a worktree off.
    #[must_use]
    pub fn repo_bare(&self, repo: &RepoName) -> Utf8PathBuf {
        self.repo_dir(repo).join(".bare")
    }

    /// `<hall>/.ivar/repos/<repo>/<branch>/` — a worktree off that bare, on
    /// `branch`. `branch` may itself contain `/` (`feat/auth-v2` is normal
    /// git), which nests further directories here — that is expected.
    #[must_use]
    pub fn repo_worktree(&self, repo: &RepoName, branch: &BranchName) -> Utf8PathBuf {
        self.repo_dir(repo).join(branch.as_str())
    }

    /// `<hall>/.ivar/features/<feature>/` — promotion records.
    #[must_use]
    pub fn feature_dir(&self, feature: &FeatureName) -> Utf8PathBuf {
        self.features_dir().join(feature.as_str())
    }

    /// `<hall>/.ivar/features/<feature>/review/comments.json` — local review
    /// comments on the feature's changes.
    #[must_use]
    pub fn review_comments_file(&self, feature: &FeatureName) -> Utf8PathBuf {
        self.feature_dir(feature)
            .join("review")
            .join("comments.json")
    }

    /// `<hall>/.ivar/features/<feature>/<feature>.code-workspace` — multi-root
    /// workspace file opening promoted repos writable and context repos read-only.
    #[must_use]
    pub fn feature_workspace(&self, feature: &FeatureName) -> Utf8PathBuf {
        self.feature_dir(feature)
            .join(format!("{feature}.code-workspace"))
    }

    /// `<hall>/.ivar/features/<feature>/remote.json` — the snapshot tip and
    /// per-repo branch tips this machine last pushed or pulled. Local: the
    /// lease source for `feature push`, never part of the snapshot.
    #[must_use]
    pub fn remote_record(&self, feature: &FeatureName) -> Utf8PathBuf {
        self.feature_dir(feature).join("remote.json")
    }

    /// `<hall>/.ivar/features/<feature>/.pull-staging/` — where `feature pull`
    /// restores a snapshot before moving its files into place. Left behind
    /// only by an interrupted pull, which the next pull finishes.
    #[must_use]
    pub fn pull_staging_dir(&self, feature: &FeatureName) -> Utf8PathBuf {
        self.feature_dir(feature).join(".pull-staging")
    }

    /// `<hall>/.ivar/features/<feature>/execution/` — the feature's current
    /// Run Receipt and its archive. The legacy importer also reads a historical
    /// board from this directory.
    #[must_use]
    pub fn execution_dir(&self, feature: &FeatureName) -> Utf8PathBuf {
        self.feature_dir(feature).join("execution")
    }

    /// `<hall>/.ivar/features/<feature>/execution/run.json` — the current Run
    /// Receipt. At most one exists; a terminal receipt is archived and this
    /// file removed before the next run creates it.
    #[must_use]
    pub fn run_receipt(&self, feature: &FeatureName) -> Utf8PathBuf {
        self.execution_dir(feature).join(RUN_FILE)
    }

    /// `<hall>/.ivar/features/<feature>/execution/workflow-override.json` — the
    /// explicit model override of the current run. It sits in `execution/`, so
    /// it travels with the receipt it belongs to.
    #[must_use]
    pub fn workflow_override(&self, feature: &FeatureName) -> Utf8PathBuf {
        self.execution_dir(feature).join("workflow-override.json")
    }

    /// `<hall>/.ivar/features/<feature>/execution/archive/` — everything the
    /// lifecycle has finished with, kept forever.
    #[must_use]
    pub fn run_archive_dir(&self, feature: &FeatureName) -> Utf8PathBuf {
        self.execution_dir(feature).join("archive")
    }

    /// `<hall>/.ivar/features/<feature>/execution/archive/runs/` — one file
    /// per terminal receipt, named by run id.
    #[must_use]
    pub fn run_archive_runs_dir(&self, feature: &FeatureName) -> Utf8PathBuf {
        self.run_archive_dir(feature).join("runs")
    }

    /// `<hall>/.ivar/features/<feature>/execution/archive/runs/<run-id>.json` —
    /// one archived receipt.
    ///
    /// Takes a [`RunId`], not a `&str`: the id becomes a path component, and
    /// `RunId`'s only constructor validates it as a UUID. Joining an
    /// unvalidated string here is what `status --run <id>` would turn into a
    /// traversal.
    #[must_use]
    pub fn archived_run(&self, feature: &FeatureName, run: &RunId) -> Utf8PathBuf {
        self.run_archive_runs_dir(feature)
            .join(format!("{run}.json"))
    }

    /// `<hall>/.ivar/features/<feature>/execution/archive/boards/` — the raw
    /// normalized execution boards that legacy import consumed.
    #[must_use]
    pub fn board_archive_dir(&self, feature: &FeatureName) -> Utf8PathBuf {
        self.run_archive_dir(feature).join("boards")
    }

    /// `<hall>/.ivar/features/<feature>/execution/archive/boards/<hash>.json` —
    /// one archived board, named by the SHA-256 of its own normalized bytes.
    ///
    /// Content-addressed on purpose: identical content lands on the same path,
    /// so re-running an interrupted import writes the same bytes to the same
    /// place, and different content can never overwrite an existing archive
    /// because it computes a different name.
    #[must_use]
    pub fn archived_board(&self, feature: &FeatureName, source_hash: &str) -> Utf8PathBuf {
        self.board_archive_dir(feature)
            .join(format!("{source_hash}.json"))
    }

    /// `<hall>/.ivar/features/<feature>/integration/<repo>/` — the staging
    /// area for one repo's local integration: a detached candidate worktree
    /// and a temporary source worktree, both throwaway.
    #[must_use]
    pub fn integration_dir(&self, feature: &FeatureName, repo: &RepoName) -> Utf8PathBuf {
        self.feature_dir(feature)
            .join("integration")
            .join(repo.as_str())
    }

    /// `<hall>/.ivar/features/<feature>/integration/<repo>/candidate` — the
    /// detached worktree a local integration builds and checks before the
    /// parent's branch is touched.
    #[must_use]
    pub fn integration_candidate(&self, feature: &FeatureName, repo: &RepoName) -> Utf8PathBuf {
        self.integration_dir(feature, repo).join("candidate")
    }

    /// `<hall>/.ivar/features/<feature>/integration/<repo>/source` — the
    /// temporary worktree the rebase strategy replays the child's source onto
    /// the parent in, before the parent fast-forwards to the result.
    #[must_use]
    pub fn integration_source(&self, feature: &FeatureName, repo: &RepoName) -> Utf8PathBuf {
        self.integration_dir(feature, repo).join("source")
    }

    /// `<hall>/.ivar/features/<feature>/planning/` — the feature's approval
    /// gate state (`approvals.json`). Gitignored; it reaches the same human's
    /// other machines only inside the feature's snapshot (ADR-0013), and each
    /// gate still checks its artifact's fingerprint there.
    #[must_use]
    pub fn planning_dir(&self, feature: &FeatureName) -> Utf8PathBuf {
        self.feature_dir(feature).join("planning")
    }

    /// `<hall>/.ivar/features/<feature>/planning/linear.json` — the Linear
    /// issue the feature is planned from. Absent for one planned on disk.
    #[must_use]
    pub fn linear_link(&self, feature: &FeatureName) -> Utf8PathBuf {
        self.planning_dir(feature).join("linear.json")
    }

    /// `<hall>/.ivar/features/<feature>/sessions/<id>/` — a feature-session
    /// view dir.
    #[must_use]
    pub fn feature_session(&self, feature: &FeatureName, session: &SessionId) -> Utf8PathBuf {
        self.feature_dir(feature)
            .join("sessions")
            .join(session.as_str())
    }

    /// `<hall>/.ivar/features/<feature>/sessions/` — every feature-session
    /// view dir. `feature close` removes the whole tree to stop a feature's
    /// live sessions in one step.
    #[must_use]
    pub fn feature_sessions_dir(&self, feature: &FeatureName) -> Utf8PathBuf {
        self.feature_dir(feature).join("sessions")
    }

    /// `<hall>/.ivar/sessions/<id>/` — a discovery-session view dir.
    #[must_use]
    pub fn discovery_session(&self, session: &SessionId) -> Utf8PathBuf {
        self.ivar_dir().join("sessions").join(session.as_str())
    }

    /// `<view_dir>/.tmp/` — a session scratch directory, for an agent
    /// temporary files.
    ///
    /// Takes the view dir rather than a session identity, because that
    /// is the one input: both session kinds answer the same way, and
    /// the hall root does not enter the answer. Associated rather than
    /// a method for the same reason — callers holding only a view dir
    /// need it.
    ///
    /// Inside the view dir, so it is already in the session writable set
    /// and is torn down with the view dir by `ivar session stop`.
    #[must_use]
    pub fn session_scratch(view_dir: &Utf8Path) -> Utf8PathBuf {
        view_dir.join(crate::domain::session::SCRATCH_DIR)
    }
}
