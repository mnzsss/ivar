//! The values [`Git`](crate::git::Git) takes and returns.

use camino::{Utf8Path, Utf8PathBuf};

/// What is at a path, as far as git is concerned.
///
/// Three states rather than a `bool`, because the two non-repository cases need
/// different answers: nothing there means "go ahead and create it", and
/// something-git-does-not-recognise means "stop and ask a human". Collapsing
/// them would hand a partial clone straight back to `git clone`, whose refusal
/// names the symptom (target not empty) and not the cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetState {
    /// Nothing exists at the path.
    Absent,
    /// A git repository — bare, or with a worktree.
    Repository,
    /// Something exists and git does not recognise it: a partial clone, or a
    /// directory made by hand.
    Occupied,
}

/// What one path holds in a commit: git's filemode, and the SHA-256 of the
/// blob's bytes.
///
/// The *baseline* half of run evidence. A run's starting commit is the only
/// description of every clean tracked path at start — copying those into the
/// receipt would be storage for nothing, since the commit already holds them —
/// so a comparison at finish reads them back from here.
///
/// **No content, ever.** The hash leaves this module and the bytes do not,
/// which is what keeps a Run Receipt from becoming an archive of someone's
/// working tree.
///
/// The hash is SHA-256 of the blob, *not* git's own SHA-1 object id: it has to
/// compare equal to a hash taken over the same path in the worktree, and those
/// are hashed with `infra::hash`. For a symlink (`mode` `120000`) the blob's
/// bytes *are* the link target, so a retargeted symlink hashes differently
/// while its content-as-a-file would not exist to hash at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobEvidence {
    /// Git's filemode: `100644`, `100755`, or `120000` for a symlink.
    /// Recorded because flipping the executable bit is a change no content
    /// hash can see.
    pub mode: u32,
    /// SHA-256 of the blob's bytes, lowercase hex.
    pub sha256: String,
}

/// One commit's place in a branch-divergence report.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CommitInfo {
    /// The full commit id — rendered short where it is shown, but kept in full
    /// in the value so the JSON surface is unambiguous.
    pub sha: String,
    /// The first line of the commit message, the sentence a human reads.
    pub subject: String,
}

/// How a local branch and its remote counterpart relate when they cannot be
/// fast-forwarded — the "diagnose" view of `ivar repo pull`.
///
/// Read-only by construction: it walks commits and counts them, and never
/// moves a ref or touches the worktree.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Divergence {
    /// Commits the local branch has that the remote does not — the work that
    /// exists only here. Empty when the branch is merely behind.
    pub local_only: Vec<CommitInfo>,
    /// Commits the remote has that the local branch does not — the work that
    /// landed upstream but not here. Empty when the branch is merely ahead.
    pub remote_only: Vec<CommitInfo>,
}

impl Divergence {
    /// How many commits the local branch is ahead of the remote.
    #[must_use]
    pub fn ahead(&self) -> usize {
        self.local_only.len()
    }

    /// How many commits the local branch is behind the remote.
    #[must_use]
    pub fn behind(&self) -> usize {
        self.remote_only.len()
    }
}

/// Selects which remote files to read and bounds the size of each blob.
#[derive(Debug)]
pub struct IncomingFilter<'a> {
    pub under: &'a Utf8Path,
    pub accepts: fn(&str) -> bool,
    pub max_blob_bytes: u64,
}

/// One remote file change. A deletion carries no content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingFile {
    pub path: Utf8PathBuf,
    pub content: Option<Vec<u8>>,
}

/// Files modified/added/untracked and files deleted between a base commit and
/// the working tree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeDiff {
    /// Files added, modified, untracked, or renamed to.
    pub modified_or_added: Vec<Utf8PathBuf>,
    /// Files deleted or renamed from.
    pub deleted: Vec<Utf8PathBuf>,
}

/// A git operation that stopped half-way and left the repository waiting for a
/// human (or an agent) to finish it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Operation {
    /// `git merge` stopped on a conflict (`MERGE_HEAD`).
    Merge,
    /// `git rebase` is stopped, or running (`rebase-merge/`, `rebase-apply/`).
    Rebase,
    /// `git cherry-pick` stopped on a conflict (`CHERRY_PICK_HEAD`).
    CherryPick,
}

impl std::fmt::Display for Operation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Merge => "merge",
            Self::Rebase => "rebase",
            Self::CherryPick => "cherry-pick",
        })
    }
}

/// Why a repository is not in a state anything may be committed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// The directory is not a git repository.
    NotARepository,
    /// `HEAD` names no branch, so a commit would belong to no branch at all.
    DetachedHead,
    /// An [`Operation`] is in progress; a commit now would become part of it.
    InProgress(Operation),
}

impl std::fmt::Display for SkipReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotARepository => f.write_str("the hall is not a git repository"),
            Self::DetachedHead => f.write_str("HEAD is detached"),
            Self::InProgress(operation) => write!(f, "a {operation} is in progress"),
        }
    }
}

/// What a commit helper did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitOutcome {
    /// A commit was recorded.
    Committed,
    /// Nothing was pending, so nothing was recorded.
    Nothing,
    /// The repository is not in a state to commit to; nothing was touched.
    Skipped(SkipReason),
}

/// The branch a local branch pushes to and pulls from.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Upstream {
    /// The remote's name (`origin`).
    pub remote: String,
    /// The full ref on that remote the branch is merged with
    /// (`refs/heads/main`).
    pub branch_ref: String,
    /// The remote-tracking branch as a human writes it (`origin/main`).
    pub name: String,
}

/// Where a repository stands relative to its remote, and whether anything is
/// half-done in it. Read-only: gathering it moves no ref and touches no file.
///
/// `ahead` and `behind` are counted against the *local* remote-tracking ref,
/// so they are as fresh as the last fetch — a repository that has not fetched
/// recently can be behind without saying so. That is the right answer for "is
/// there something to push?", which is what the hall sync asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoState {
    /// Whether the path is a git repository at all.
    pub is_repository: bool,
    /// The branch `HEAD` names, or `None` when it is detached.
    pub branch: Option<String>,
    /// A merge, rebase or cherry-pick that has not finished.
    pub operation: Option<Operation>,
    /// Where the branch pushes to, or `None` when it has no upstream.
    pub upstream: Option<Upstream>,
    /// Commits the branch has that its upstream does not.
    pub ahead: usize,
    /// Commits the upstream has that the branch does not.
    pub behind: usize,
}

impl RepoState {
    /// The state of a path that is not a repository.
    #[must_use]
    pub fn not_a_repository() -> Self {
        Self {
            is_repository: false,
            branch: None,
            operation: None,
            upstream: None,
            ahead: 0,
            behind: 0,
        }
    }

    /// Why nothing may be committed here, or `None` when something may.
    ///
    /// An unfinished operation wins over a detached `HEAD`: a rebase detaches
    /// `HEAD` itself, and "a rebase is in progress" is the sentence that says
    /// what to do about it.
    #[must_use]
    pub fn skip_reason(&self) -> Option<SkipReason> {
        if !self.is_repository {
            return Some(SkipReason::NotARepository);
        }
        if let Some(operation) = self.operation {
            return Some(SkipReason::InProgress(operation));
        }
        self.branch.is_none().then_some(SkipReason::DetachedHead)
    }

    /// Whether both sides have commits the other lacks.
    #[must_use]
    pub fn diverged(&self) -> bool {
        self.ahead > 0 && self.behind > 0
    }
}

/// What a push came back with, when it reached the remote and was answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushOutcome {
    /// The remote took the commits.
    Pushed,
    /// The remote refused because it holds commits the local branch lacks.
    /// Carries git's own output.
    NonFastForward(String),
}

/// One path an interrupted merge or rebase could not combine, with the blob
/// each side holds for it.
///
/// `ours` and `theirs` are git's index stages 2 and 3. During a **rebase**
/// they are swapped from what the words suggest: `ours` is the branch being
/// rebased *onto* (the remote), and `theirs` is the commit being replayed
/// (the local work).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    /// The hall-relative path.
    pub path: Utf8PathBuf,
    /// The blob id at stage 2, `None` when that side deleted the path.
    pub ours: Option<String>,
    /// The blob id at stage 3, `None` when that side deleted the path.
    pub theirs: Option<String>,
}

/// Which side of a conflict to put in the worktree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// Stage 2; the branch being rebased onto, in a rebase.
    Ours,
    /// Stage 3; the commit being replayed, in a rebase.
    Theirs,
}

/// One worktree registered with a bare repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeEntry {
    pub path: Utf8PathBuf,
    /// `None` for the bare entry and detached worktrees.
    pub branch: Option<String>,
    pub detached: bool,
    /// Commit recorded by Git for this worktree.
    pub head: Option<String>,
    /// Git still holds the registration but its directory is gone.
    pub prunable: bool,
}
