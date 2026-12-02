//! The only module that knows git exists.
//!
//! # One trait, two backends
//!
//! Reads go through `git2` ([`read`]); mutations and anything touching a remote
//! shell out to the `git` binary ([`exec`]). Callers see [`Git`] and cannot tell
//! which half answered. ADR-0001 §3 has the full reasoning; the short version is
//! that the worst bug in the closest prior art was libgit2's SSH transport
//! against a key held in hardware, and that `git worktree add` through the CLI
//! produces a stock layout — which is the cheapest way to pass the third-party
//! git-TUI gate (`lazygit` broke on output that was perfectly legal).
//!
//! The split also makes `depends=('git')` in the PKGBUILD coherent rather than
//! contradictory: the binary genuinely is required.
//!
//! # Why this is a trait when nothing mocks it
//!
//! Tests never fake git. `tempfile::TempDir` plus a real `git init` is fast,
//! hermetic, and exercises the thing that actually ships — that rule is in
//! ARCHITECTURE.md and this module keeps it.
//!
//! The trait is not there for substitution. It is there so `action` is generic
//! over [`Git`] and therefore *cannot* reach around it into [`exec`] or
//! [`read`] for the one call where shelling out looked easier. Which backend
//! serves an operation is this module's decision to change, and a caller that
//! named `exec::clone_bare` directly would freeze it.
//!
//! # Layering
//!
//! `git` may import `infra` and `error`. Not `domain` — so branch and repo
//! names arrive here as `&str`, already validated by the newtypes in
//! [`crate::domain::name`] before they get this far. This module re-validates
//! nothing and assumes nothing; it passes what it is given to git and reports
//! what git says.
//!
// `pub(crate)`, so the boundary above is a fact and not a promise: nothing
// outside this module — in this crate or out of it — can name
// `git::exec::clone_bare` and freeze which backend serves an operation.
pub mod credential;
pub(crate) mod error;
pub(crate) mod exec;
pub(crate) mod protect;
pub(crate) mod read;

pub use self::error::Error;
pub use self::protect::Protection;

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
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// Everything `ivar` asks git to do.
///
/// See the module doc comment for why this is a trait. [`System`] is the one
/// production implementation; it routes each operation to whichever backend
/// ADR-0001 §3 assigns it.
pub trait Git {
    /// What is at `path`: a repository, something else, or nothing.
    ///
    /// Answers about `path` exactly, never about a repository above it. A
    /// walk-up answer would make "is this worktree materialised?" return true
    /// for an empty directory inside a hall that happens to be a git repo
    /// itself, which is precisely the question `sync` asks.
    ///
    /// This is one operation rather than "is it a repo?" plus "does anything
    /// exist?" at the caller, because every caller needs the same three-way
    /// answer and assembling it twice is how the two assemblies diverge.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `path`'s metadata cannot be read.
    fn target_state(&self, path: &Utf8Path) -> Result<TargetState, Error>;

    /// The branch `HEAD` points at in the repository at `git_dir`, without the
    /// `refs/heads/` prefix.
    ///
    /// Reads the symbolic ref rather than resolving it, so a freshly cloned
    /// repository whose default branch has no commits yet still answers. That
    /// is not a corner case: `git clone --bare` of an empty repository is how a
    /// hall gets its first repo when the remote was created moments ago.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `git_dir` is not a git repository or its HEAD cannot be read.
    fn head_branch(&self, git_dir: &Utf8Path) -> Result<String, Error>;

    /// The git administrative directory backing the worktree at `path`.
    ///
    /// For a linked worktree this is `<bare>/worktrees/<name>/`, not the bare
    /// repository itself. That distinction is what makes it a good home for
    /// per-worktree bookkeeping: removing and re-adding the worktree destroys
    /// it, so nothing stale survives into a worktree that has been rebuilt from
    /// scratch.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `path` is not a worktree or its git directory cannot be resolved.
    fn worktree_git_dir(&self, path: &Utf8Path) -> Result<Utf8PathBuf, Error>;

    /// Clone `url` into `dest` as a bare repository.
    ///
    /// Touches the network, so it shells out. `dest` must not exist; git
    /// refuses a non-empty target itself, and this module does not second-guess
    /// that.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the clone fails — network failure, an invalid `url`, or `dest` already existing.
    fn clone_bare(&self, url: &str, dest: &Utf8Path) -> Result<(), Error>;

    /// Clone `url` into `dest` as a bare repository, prefixing worktree paths
    /// with `prefix`.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the clone fails — network failure, an invalid
    /// `url`, or `dest` already existing.
    fn clone_bare_prefixed(&self, url: &str, dest: &Utf8Path, prefix: &str) -> Result<(), Error> {
        exec::clone_bare_prefixed(url, dest, prefix)
    }

    /// Configure the bare repository at `git_dir` to keep remote-tracking refs
    /// under `refs/remotes/origin/*`.
    ///
    /// [`Self::clone_bare`] already does this for a repo it created; this is
    /// the repair for the ones cloned before it did. Idempotent, so `sync` can
    /// call it on every run without asking whether it is needed.
    ///
    /// A bare clone with no fetch refspec — git's own default — has an empty
    /// `refs/remotes/`, and that is what makes `git push --force-with-lease`
    /// answer "stale info" in a hall and nowhere else: with no tracking ref
    /// there is nothing to lease against.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if git's config cannot be read or written at `git_dir`.
    fn ensure_remote_tracking(&self, git_dir: &Utf8Path) -> Result<(), Error>;

    /// Make committing on `default_branch` refuse in the worktree at
    /// `default_worktree`, and nowhere else.
    ///
    /// Idempotent, so `sync` can call it on every run. Deliberately has no
    /// default body: a new implementation of this trait that silently does not
    /// protect anything is the bug this whole seam exists to prevent.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the protection hook cannot be installed at `git_dir`.
    fn protect_default_branch(
        &self,
        git_dir: &Utf8Path,
        default_worktree: &Utf8Path,
        default_branch: &str,
    ) -> Result<protect::Protection, Error>;

    /// Add a worktree at `dest`, checked out on the existing `branch`, off the
    /// bare repository at `git_dir`.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `branch` does not exist or `dest` cannot be created.
    fn add_worktree(&self, git_dir: &Utf8Path, dest: &Utf8Path, branch: &str) -> Result<(), Error>;

    /// Fetch from the remote configured in `git_dir`, pruning deleted
    /// refs. `Ok(())` means the fetch completed — with `--quiet`, a
    /// no-op fetch is indistinguishable from one that pulled new commits,
    /// and that is fine: the exit code is the answer.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the remote cannot be reached or the fetch fails.
    fn fetch(&self, git_dir: &Utf8Path) -> Result<(), Error>;

    /// Every local branch in `git_dir`, without the `refs/heads/` prefix.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `git_dir` is not a git repository or its refs cannot be read.
    fn list_branches(&self, git_dir: &Utf8Path) -> Result<Vec<String>, Error>;

    /// Every remote-tracking branch of `origin` in `git_dir`, without the
    /// `refs/remotes/origin/` prefix, sorted lexically.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `git_dir` is not a git repository or its refs cannot be read.
    fn list_origin_branches(&self, git_dir: &Utf8Path) -> Result<Vec<String>, Error> {
        read::list_origin_branches(git_dir)
    }

    /// Create local `branch` tracking `refs/remotes/origin/<branch>` and add a
    /// worktree at `dest` checked out on it — `git worktree add --track -b
    /// <branch> <dest> refs/remotes/origin/<branch>`.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the tracking ref does not exist or the branch/worktree cannot be created.
    fn add_worktree_tracking_origin(
        &self,
        git_dir: &Utf8Path,
        branch: &str,
        dest: &Utf8Path,
    ) -> Result<(), Error> {
        exec::add_worktree_tracking_origin(git_dir, branch, dest)
    }

    /// Create `branch` off `from_branch` in the bare repository at `git_dir`
    /// and add a worktree at `dest` checked out on it — `git worktree add -b
    /// <branch> <dest> <from_branch>` in one call.
    ///
    /// `from_branch` must exist; git refuses otherwise. This is the one
    /// worktree-creating operation that also creates its branch, which is
    /// exactly what `feature promote` needs and what `sync`'s
    /// [`Self::add_worktree`] deliberately does not do.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `from_branch` does not exist or the branch/worktree cannot be created.
    fn create_branch_and_worktree(
        &self,
        git_dir: &Utf8Path,
        branch: &str,
        from_branch: &str,
        dest: &Utf8Path,
    ) -> Result<(), Error>;

    /// Fetch `branch` from the remote into the worktree at `path` — the fetch
    /// half of a default-branch refresh (`repo pull`).
    ///
    /// Runs *inside* the worktree (`git -C`), which is what makes it safe in
    /// this architecture: the fetch lands in `FETCH_HEAD` and moves no branch
    /// ref, so a feature worktree's branch — sharing this bare's refs — is
    /// untouched. Remote-tracking refs are updated alongside it, so a lease
    /// taken after a `repo pull` is current.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the remote cannot be reached or `branch` does not exist there.
    fn fetch_branch(&self, worktree: &Utf8Path, branch: &str) -> Result<(), Error>;

    /// Fast-forward the worktree at `path` to the tip its preceding
    /// [`Self::fetch_branch`] left in `FETCH_HEAD` — `git merge --ff-only
    /// FETCH_HEAD`.
    ///
    /// Advances the worktree's checked-out branch and its files. Refuses when
    /// the branch diverged and cannot be fast-forwarded, which the caller
    /// reports as "skipped" — never as a batch abort.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the branch cannot be fast-forwarded (e.g. it diverged).
    fn fast_forward(&self, worktree: &Utf8Path) -> Result<(), Error>;

    /// Attach the worktree's `HEAD` to the existing local `branch` —
    /// `git switch <branch>`. Used to re-attach a default-branch worktree
    /// left on a detached `HEAD`.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the branch does not exist or the switch is refused.
    fn switch_branch(&self, worktree: &Utf8Path, branch: &str) -> Result<(), Error>;

    /// Remove the worktree at `dest` from the repository at `git_dir`.
    ///
    /// Forced: git refuses to remove a worktree with uncommitted changes, and
    /// that refusal is the guard a cascade caller (repo deregister) has
    /// already decided to override before it calls here.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the worktree cannot be removed.
    fn remove_worktree(&self, git_dir: &Utf8Path, dest: &Utf8Path) -> Result<(), Error>;

    /// Every worktree registered with the bare repository at `git_dir`.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if git cannot list the worktrees.
    fn list_worktrees(&self, git_dir: &Utf8Path) -> Result<Vec<WorktreeEntry>, Error> {
        exec::list_worktrees(git_dir)
    }

    /// Drop every registration of the bare repository at `git_dir` whose
    /// directory no longer exists.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if git cannot prune.
    fn prune_worktrees(&self, git_dir: &Utf8Path) -> Result<(), Error> {
        exec::prune_worktrees(git_dir)
    }

    /// Add a throwaway worktree at `dest`, detached at `revision` — no branch
    /// is created or moved. The temporary candidate worktrees local
    /// integration builds are materialised here, so the parent's branch is
    /// untouched while the candidate is checked.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `revision` does not exist or `dest` cannot be created.
    fn add_detached_worktree(
        &self,
        git_dir: &Utf8Path,
        dest: &Utf8Path,
        revision: &str,
    ) -> Result<(), Error>;

    /// Create `branch` at `revision` in the repository at `git_dir`. Used for
    /// the temporary `ivar-integrate/<feature>/<repo>` branches only.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `revision` does not exist or `branch` already exists.
    fn create_branch(&self, git_dir: &Utf8Path, branch: &str, revision: &str) -> Result<(), Error>;

    /// Delete `branch` in the repository at `git_dir`. Used for the temporary
    /// `ivar-integrate/...` branches only, after their worktrees are gone.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `branch` does not exist or cannot be deleted.
    fn delete_branch(&self, git_dir: &Utf8Path, branch: &str) -> Result<(), Error>;

    /// `git -C <worktree> merge --no-ff -m <message> <source>` — a merge commit
    /// that is never a fast-forward, with `message` as its full message (so no
    /// editor opens).
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the merge fails, e.g. on a conflict.
    fn merge_no_ff(&self, worktree: &Utf8Path, source: &str, message: &str) -> Result<(), Error>;

    /// `git -C <worktree> merge --squash <source>` followed by
    /// `git commit -m <message>` — the squash strategy's two steps.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the squash merge or the following commit fails, e.g. on a conflict.
    fn squash_merge(&self, worktree: &Utf8Path, source: &str, message: &str) -> Result<(), Error>;

    /// `git -C <worktree> merge --ff-only <revision>` — advance the
    /// checked-out branch and its files to `revision`. Refuses when the
    /// branch diverged.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the branch cannot be fast-forwarded to `revision`.
    fn fast_forward_to(&self, worktree: &Utf8Path, revision: &str) -> Result<(), Error>;

    /// Whether the worktree at `path` has uncommitted changes — tracked or
    /// untracked. Empty `git status --porcelain` output means clean.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `git status` cannot be run at `path`.
    fn worktree_dirty(&self, path: &Utf8Path) -> Result<bool, Error>;

    /// Whether a rebase is in progress in the worktree at `path`.
    ///
    /// # Errors
    ///
    /// Never returns [`Error`]; kept fallible to match this trait's other read operations.
    fn is_rebase_in_progress(&self, path: &Utf8Path) -> Result<bool, Error> {
        Ok(read::is_rebase_in_progress(path))
    }

    /// The worktree at `path`'s uncommitted divergence from its last commit —
    /// `git diff HEAD`, staged and unstaged, tracked files only. Empty when
    /// the worktree is clean; untracked files are invisible to `git diff` by
    /// design.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `git diff` cannot be run at `path`.
    fn diff_worktree(&self, path: &Utf8Path) -> Result<String, Error>;

    /// Every path in the worktree at `path` that diverges from its last
    /// commit, worktree-relative — tracked edits *and* untracked files.
    ///
    /// [`Self::worktree_dirty`] answers whether anything changed and
    /// [`Self::diff_worktree`] answers how the tracked content changed; this
    /// answers *which files*, which is the question the write-contract audit
    /// asks. Untracked files are included because a file created outside a
    /// contract is exactly the violation worth catching, and `git diff` cannot
    /// see one.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the worktree's changed paths cannot be determined.
    fn changed_paths(&self, path: &Utf8Path) -> Result<Vec<Utf8PathBuf>, Error>;

    /// The commit the worktree at `path` is on — `git rev-parse HEAD`.
    ///
    /// [`Self::changed_paths`] answers "what diverges from HEAD *now*", which
    /// a `git commit` empties: the writes are still on the branch, but HEAD
    /// moved to include them. Recording HEAD before a run is what lets
    /// [`Self::paths_committed_since`] see the half of a run that got
    /// committed.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `path` is not a git worktree or HEAD cannot be resolved.
    fn head_commit(&self, path: &Utf8Path) -> Result<String, Error>;

    /// Every path whose content differs between commit `since` and the
    /// worktree at `path`'s current commit — `git diff --name-only <since>
    /// HEAD`, worktree-relative.
    ///
    /// Together with [`Self::changed_paths`] this is the whole of what a run
    /// changed: what it committed, plus what it left uncommitted. Neither
    /// alone is enough, and `changed_paths` alone is the one that reads a run
    /// which committed its work as a run that did nothing.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `since` does not exist or the diff cannot be computed.
    fn paths_committed_since(
        &self,
        path: &Utf8Path,
        since: &str,
    ) -> Result<Vec<Utf8PathBuf>, Error>;

    /// Every path the worktree at `path`'s `HEAD` changed since it forked
    /// from `base` — `git diff --name-only --no-renames <base>...HEAD`.
    ///
    /// The merge-base diff, not a diff against `base`'s tip: it names what the
    /// branch itself did and leaves out what `base` gained since. Renames are
    /// not collapsed, so a moved file names both its old and its new path.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `base` does not exist or shares no history with `HEAD`.
    fn paths_changed_since_fork(
        &self,
        path: &Utf8Path,
        base: &str,
    ) -> Result<Vec<Utf8PathBuf>, Error> {
        exec::paths_changed_since_fork(path, base)
    }

    /// What `path` held in `commit`, in the repository at `worktree`.
    /// `Ok(None)` when the commit's tree has nothing at that path.
    ///
    /// The baseline resolver for run evidence: [`Self::changed_paths`] and
    /// [`Self::paths_committed_since`] between them name every path a run may
    /// have touched, and this answers what each of them looked like before it
    /// did. A path that was clean at start has no recorded evidence — its
    /// starting content *is* whatever the starting commit holds, and this is
    /// how that is read back.
    ///
    /// `Ok(None)` also covers a path that names something other than a blob —
    /// a directory, or a submodule gitlink. Neither is a file a receipt
    /// describes, and both are unreachable from the path sets above, which
    /// only ever name blobs.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `commit` does not exist in `worktree`.
    fn path_at_commit(
        &self,
        worktree: &Utf8Path,
        commit: &str,
        path: &Utf8Path,
    ) -> Result<Option<BlobEvidence>, Error>;

    /// How many commits `branch` has that `base` does not, in the repository
    /// at `git_dir` — `git rev-list --count <base>..<branch>`.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `base` or `branch` does not exist in `git_dir`.
    fn commits_ahead(&self, git_dir: &Utf8Path, base: &str, branch: &str) -> Result<u64, Error>;

    /// Whether `commit` (a full sha) lies on the first-parent history of
    /// `from`, strictly behind it: a branch that never carried a commit of
    /// its own, as opposed to one merged in as a second parent.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `from` or `commit` does not exist in `git_dir`.
    fn first_parent_reaches(
        &self,
        git_dir: &Utf8Path,
        from: &str,
        commit: &str,
    ) -> Result<bool, Error> {
        exec::first_parent_reaches(git_dir, from, commit)
    }

    /// Whether `ancestor` is an ancestor of `descendant` — reachable from it by
    /// following parent links — in the repository at `git_dir`.
    ///
    /// A pure, local read (`git merge-base --is-ancestor`, through
    /// `git2::Repository::graph_descendant_of`), so it goes through [`read`]
    /// rather than the shell — ADR-0001 §3.
    ///
    /// Either revision can fail to exist, and that is git's own refusal —
    /// [`Error::Refused`] carrying its sentence, never `Ok(false)`. Collapsing
    /// "no such revision" into "not an ancestor" would tell a caller a branch
    /// never merged when the honest answer is that it was asked about a commit
    /// that was never there.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Refused`] if `ancestor` or `descendant` does not exist in `git_dir`.
    fn is_ancestor(
        &self,
        git_dir: &Utf8Path,
        ancestor: &str,
        descendant: &str,
    ) -> Result<bool, Error>;

    /// How `local` and `remote` diverge in the repository at `git_dir` —
    /// the commits each has that the other does not.
    ///
    /// A local, read-only question (git2), so it goes through [`read`]: it
    /// answers the "cannot fast-forward" case of a default-branch refresh with
    /// the exact commits on each side, so a human can tell a branch that merely
    /// fell behind from one that genuinely diverged — and spot local commits
    /// already re-landed upstream. Either revision must exist; a missing one is
    /// [`Error::Refused`] with git's own sentence.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Refused`] if `local` or `remote` does not exist in `git_dir`.
    fn divergence(
        &self,
        git_dir: &Utf8Path,
        local: &str,
        remote: &str,
    ) -> Result<Divergence, Error>;

    /// The commit both `a` and `b` descend from — `git merge-base <a> <b>`,
    /// through git2.
    ///
    /// The starting point for "is the local work already upstream?": the
    /// cumulative diff from the merge-base to the local tip is what the remote
    /// would have had to re-land. Either revision must exist.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `a` or `b` does not exist, or they share no common ancestor.
    fn merge_base(&self, git_dir: &Utf8Path, a: &str, b: &str) -> Result<String, Error>;

    /// The stable patch-id of one commit's diff — `git show <commit> --format=
    /// | git patch-id --stable`, in the worktree at `worktree`.
    ///
    /// Patch-id is git's fingerprint for "the same change", stable across
    /// authorship, message, and rebase: it is what recognises a commit that was
    /// re-landed upstream under a new identity. Reads the commit locally, never
    /// the remote.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `commit` does not exist in `worktree`.
    fn commit_patch_id(&self, worktree: &Utf8Path, commit: &str) -> Result<String, Error>;

    /// The stable patch-id of the cumulative diff between `base` and `tip` —
    /// `git diff <base> <tip> | git patch-id --stable`, in `worktree`.
    ///
    /// The squash-shaped counterpart to [`Self::commit_patch_id`]: it
    /// fingerprints a *range* of commits as one change, which is what a
    /// squash-merged re-landing of several local commits looks like upstream.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `base` or `tip` does not exist in `worktree`.
    fn diff_patch_id(&self, worktree: &Utf8Path, base: &str, tip: &str) -> Result<String, Error>;

    /// `git -C <worktree> reset --hard <revision>` — move the checked-out
    /// branch (and its files) to `revision`, discarding any local commits
    /// beyond it.
    ///
    /// Destructive by definition: the caller has already verified the commits
    /// being dropped are duplicates of work that landed elsewhere, and that the
    /// worktree is clean. Runs inside the worktree, like [`Self::fast_forward`].
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the reset fails, e.g. `revision` does not exist.
    fn reset_hard(&self, worktree: &Utf8Path, revision: &str) -> Result<(), Error>;

    /// The commit id `revision` names in the repository at `git_dir` —
    /// `git rev-parse <revision>`, through git2.
    ///
    /// A revision that does not exist is [`Error::Refused`] with git's own
    /// sentence, never `Ok` — receipt freshness reads the child branch's tip
    /// and must distinguish "branch moved" from "branch never existed".
    ///
    /// # Errors
    ///
    /// Returns [`Error::Refused`] if `revision` does not exist in `git_dir`.
    fn revision_commit(&self, git_dir: &Utf8Path, revision: &str) -> Result<String, Error>;

    /// The commit `remote` holds `branch` at — `git ls-remote <remote>
    /// refs/heads/<branch>` — or `None` when the remote does not have it.
    ///
    /// The only honest answer to "has this been pushed?". An upstream or a
    /// remote-tracking ref would be a local proxy for it, and a wrong one:
    /// [`Self::push`] pushes to a URL, which git records nothing about.
    ///
    /// Reaching the remote can fail; that is [`Error::Refused`] and means the
    /// question is unanswered, never that the branch is absent.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `remote` cannot be reached.
    fn remote_branch_tip(
        &self,
        git_dir: &Utf8Path,
        remote: &str,
        branch: &str,
    ) -> Result<Option<String>, Error>;

    /// Push `from` to `to` on `remote`, from the repository at `git_dir`.
    ///
    /// `to` is a full ref (`refs/heads/<name>`); `remote` is the URL, so the
    /// push goes exactly where the preview said it would.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the push is rejected or the remote cannot be reached.
    fn push(&self, git_dir: &Utf8Path, remote: &str, from: &str, to: &str) -> Result<(), Error>;

    /// [`Self::push`], replacing the remote branch — but only while it is
    /// still at `expected_tip`: `git push
    /// --force-with-lease=<to>:<expected_tip> <remote> <from>:<to>`.
    ///
    /// The lease names its tip, so git never falls back on a remote-tracking
    /// ref, which a fetch can move onto a commit ivar never pushed. `to` is
    /// mapped under the repository's ref prefix exactly as [`Self::push`] maps
    /// it. On success the local `refs/remotes/origin/<branch>` tracking ref
    /// is updated, as [`Self::push`] does.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the remote branch is no longer at `expected_tip`
    /// (the lease fails), or the push otherwise fails.
    fn push_with_lease(
        &self,
        git_dir: &Utf8Path,
        remote: &str,
        from: &str,
        to: &str,
        expected_tip: &str,
    ) -> Result<(), Error> {
        exec::push_with_lease(git_dir, remote, from, to, expected_tip)
    }

    /// `git -C <worktree> rebase <branch>` — replay the worktree's branch on
    /// top of `<branch>`.
    ///
    /// A conflict (or any refusal) is [`Error::Refused`] carrying git's own
    /// stderr; the caller runs [`Self::abort_rebase`] and reports the repo as
    /// conflicted rather than aborting the batch.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Refused`] if the rebase conflicts or otherwise fails.
    fn rebase_branch(&self, worktree: &Utf8Path, branch: &str) -> Result<(), Error>;

    /// `git -C <worktree> rebase --abort` — abandon an in-progress rebase and
    /// restore the branch to where it was before it started.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if no rebase is in progress or the abort fails.
    fn abort_rebase(&self, worktree: &Utf8Path) -> Result<(), Error>;

    /// `git --git-dir <git_dir> branch -m <from> <to>` — relabel a local
    /// branch, in place.
    ///
    /// A metadata-only ref rename in the bare repository: it does not touch
    /// any worktree's checked-out files, index, or staged changes, and it
    /// updates the symbolic `HEAD` of any worktree that had `from` checked
    /// out, so that worktree's `HEAD` names `to` immediately afterwards —
    /// dirty, staged, and untracked content all ride along untouched.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `from` does not exist or `to` already exists.
    fn rename_branch(&self, git_dir: &Utf8Path, from: &str, to: &str) -> Result<(), Error>;

    /// `git --git-dir <git_dir> worktree move <from> <to>` — relocate a
    /// worktree's directory and repair git's own registration of it.
    ///
    /// Unlike a bare `fs::rename`, this keeps the bare repository's
    /// `worktrees/<name>/gitdir` pointing at the worktree's new location, so
    /// `git` invoked from inside the moved worktree keeps working. `to`'s
    /// parent directory is created first when missing — the destination is a
    /// branch-derived path that may nest one level deeper than any directory
    /// that already exists.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the worktree cannot be relocated or git's registration cannot be repaired.
    fn move_worktree(
        &self,
        git_dir: &Utf8Path,
        from: &Utf8Path,
        to: &Utf8Path,
    ) -> Result<(), Error>;

    /// Publish `branch` at exactly `at` on `remote`, but only if `remote`
    /// does not already have `branch` — `git push
    /// --force-with-lease="refs/heads/<branch>:" <remote>
    /// <at>:refs/heads/<branch>`.
    ///
    /// The empty expected-tip form of `--force-with-lease` is git's own
    /// "create, never overwrite" compare-and-swap: the push is refused if
    /// `branch` already exists on `remote`, which is what keeps a rename from
    /// clobbering a branch someone else published under the destination name
    /// between preflight and this call. On success the local
    /// `refs/remotes/origin/<branch>` tracking ref is updated to `at`, the
    /// same bookkeeping [`Self::push`] performs, and under the same condition
    /// (only when `remote` is origin's own configured URL).
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `branch` already exists on `remote` (the compare-and-swap fails) or the push otherwise fails.
    fn publish_remote_branch(
        &self,
        git_dir: &Utf8Path,
        remote: &str,
        branch: &str,
        at: &str,
    ) -> Result<(), Error>;

    /// Delete `branch` on `remote`, but only if it is still at `expected_tip`
    /// — `git push --force-with-lease="refs/heads/<branch>:<expected_tip>"
    /// <remote> :refs/heads/<branch>`.
    ///
    /// The non-empty expected-tip form of `--force-with-lease` is git's own
    /// compare-and-delete: the push is refused — "stale info" — if `branch`
    /// moved on `remote` since `expected_tip` was captured, which is exactly
    /// the guard a rename needs before it deletes the branch it just
    /// republished under a new name. On success the local
    /// `refs/remotes/origin/<branch>` tracking ref is removed, under the
    /// same "only when `remote` is origin's own configured URL" condition as
    /// [`Self::publish_remote_branch`].
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `branch` moved past `expected_tip` on `remote` (the compare-and-delete fails) or the push otherwise fails.
    fn delete_remote_branch(
        &self,
        git_dir: &Utf8Path,
        remote: &str,
        branch: &str,
        expected_tip: &str,
    ) -> Result<(), Error>;
    /// Where the repository at `path` stands: its branch, upstream, how far
    /// ahead of or behind it, and any operation left unfinished. A path that
    /// is not a repository answers [`RepoState::not_a_repository`], not an
    /// error — "is there a repository?" is part of the question.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the repository exists but its refs cannot be read.
    fn repo_state(&self, path: &Utf8Path) -> Result<RepoState, Error> {
        read::repo_state(path)
    }

    /// Commit the changes to `paths` — and only those — in the worktree at
    /// `worktree`, with `message`.
    ///
    /// `paths` are worktree-relative. A path that is absolute or leaves the
    /// worktree, that `.gitignore` ignores (and git does not track), or that
    /// git has never seen and no longer exists, is dropped rather than
    /// committed or refused. What the user staged for any *other* path stays
    /// staged, and is not part of this commit.
    ///
    /// Runs the repository's hooks. A refusal, by a hook or otherwise, is an
    /// [`Error::Refused`] carrying git's output and leaves the index as it
    /// was.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Refused`] if git refuses the commit — a hook, a missing identity.
    fn commit_paths(
        &self,
        worktree: &Utf8Path,
        paths: &[Utf8PathBuf],
        message: &str,
    ) -> Result<CommitOutcome, Error> {
        exec::commit_paths(worktree, paths, message)
    }

    /// Commit everything pending in the worktree at `worktree` — modified,
    /// new and deleted, staged or not — respecting `.gitignore`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Refused`] if git refuses the commit — a hook, a missing identity.
    fn commit_all(&self, worktree: &Utf8Path, message: &str) -> Result<CommitOutcome, Error> {
        exec::commit_all(worktree, message)
    }

    /// Push `HEAD` to `upstream`, never forced and never prompting, giving up
    /// after a deadline.
    ///
    /// A refusal because the remote is ahead is data ([`PushOutcome`]), since
    /// the caller has a remedy for it; anything else — the network, the
    /// credentials, a hook on the remote — is an error.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Refused`] if the push fails for any reason but the remote being ahead.
    fn push_upstream(
        &self,
        worktree: &Utf8Path,
        upstream: &Upstream,
    ) -> Result<PushOutcome, Error> {
        exec::push_upstream(worktree, upstream)
    }

    /// `git pull --rebase` in the worktree at `worktree`, never prompting and
    /// never opening an editor, giving up after a deadline. A conflict leaves
    /// the rebase stopped ([`Self::is_rebase_in_progress`]).
    ///
    /// # Errors
    ///
    /// Returns [`Error::Refused`] if the fetch fails or the rebase stops.
    fn pull_rebase(&self, worktree: &Utf8Path) -> Result<(), Error> {
        exec::pull_rebase(worktree)
    }

    /// Whether a *tracked* file in the worktree differs from the index or the
    /// index from `HEAD`. Untracked files do not count: they do not stop a
    /// rebase.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `git status` cannot be run at `worktree`.
    fn tracked_changes(&self, worktree: &Utf8Path) -> Result<bool, Error> {
        exec::tracked_changes(worktree)
    }

    /// Whether the index holds changes against `HEAD`.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `git diff --cached` cannot be run at `worktree`.
    fn staged_changes(&self, worktree: &Utf8Path) -> Result<bool, Error> {
        exec::staged_changes(worktree)
    }

    /// Every path an interrupted merge or rebase could not combine, sorted.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the index cannot be listed.
    fn conflicts(&self, worktree: &Utf8Path) -> Result<Vec<Conflict>, Error> {
        exec::conflicts(worktree)
    }

    /// Write one side's version of the conflicted `path` into the worktree.
    /// The path stays conflicted until [`Self::stage_paths`] marks it resolved.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Refused`] if that side has no version of `path`.
    fn take_side(&self, worktree: &Utf8Path, path: &Utf8Path, side: Side) -> Result<(), Error> {
        exec::take_side(worktree, path, side)
    }

    /// `git add -- <paths>` — stage them as they are in the worktree, which
    /// is also how a conflicted path is marked resolved.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Refused`] if a path cannot be staged.
    fn stage_paths(&self, worktree: &Utf8Path, paths: &[Utf8PathBuf]) -> Result<(), Error> {
        exec::stage_paths(worktree, paths)
    }

    /// `git rebase --continue`, without opening an editor.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Refused`] if the rebase stops again, or cannot continue.
    fn continue_rebase(&self, worktree: &Utf8Path) -> Result<(), Error> {
        exec::continue_rebase(worktree)
    }

    /// Record the commit the rebase stopped on, resolved and staged, with
    /// `trailer` (`Key: value`) added to its message, and carry on as
    /// [`Self::continue_rebase`] does. Unlike `continue_rebase`, the
    /// repository's hooks run for the commit, and one that refuses stops it.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Refused`] if a hook refuses the commit, the rebase
    /// stops again, or it cannot continue.
    fn continue_rebase_with_trailer(
        &self,
        worktree: &Utf8Path,
        trailer: &str,
    ) -> Result<(), Error> {
        exec::continue_rebase_with_trailer(worktree, trailer)
    }

    /// The text of the blob `blob` — one side of a conflict, as listed by
    /// [`Self::conflicts`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Refused`] if the repository has no such blob.
    fn blob_text(&self, worktree: &Utf8Path, blob: &str) -> Result<String, Error> {
        exec::blob_text(worktree, blob)
    }

    /// The id and subject of the commit `revision` names in the repository at
    /// `worktree` — `HEAD` and `REBASE_HEAD` while a rebase is stopped.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Refused`] if `revision` does not resolve.
    fn commit_info(&self, worktree: &Utf8Path, revision: &str) -> Result<CommitInfo, Error> {
        exec::commit_info(worktree, revision)
    }

    /// `git rebase --skip` — drop the commit the rebase stopped on. For a
    /// commit whose conflicts were resolved by taking the other side, leaving
    /// nothing of it.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Refused`] if the rebase stops again, or cannot skip.
    fn skip_rebase(&self, worktree: &Utf8Path) -> Result<(), Error> {
        exec::skip_rebase(worktree)
    }

    /// Whether git ignores `path` inside the repository or worktree at
    /// `worktree` according to `.gitignore` rules and attributes.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `worktree` is not a git repository.
    fn is_path_ignored(&self, worktree: &Utf8Path, path: &Utf8Path) -> Result<bool, Error> {
        read::is_path_ignored(worktree, path)
    }

    /// Differences between a base commit's tree (or empty tree if `since_commit` is `None`)
    /// and the current working directory, including untracked files.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the diff cannot be computed.
    fn diff_worktree_files(
        &self,
        worktree: &Utf8Path,
        since_commit: Option<&str>,
    ) -> Result<WorktreeDiff, Error> {
        read::diff_worktree_files(worktree, since_commit)
    }

    /// Every file currently tracked in the repository index, sorted.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the repository index cannot be read.
    fn tracked_files(&self, worktree: &Utf8Path) -> Result<Vec<Utf8PathBuf>, Error> {
        read::tracked_files(worktree)
    }
}

/// One worktree registered with a bare repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeEntry {
    pub path: Utf8PathBuf,
    /// `None` for the bare entry and detached worktrees.
    pub branch: Option<String>,
    pub detached: bool,
    /// Git still holds the registration but its directory is gone.
    pub prunable: bool,
}

fn resolve_worktree(
    git: &impl Git,
    git_dir: &Utf8Path,
    branch: &str,
) -> Result<Option<WorktreeEntry>, Error> {
    Ok(git
        .list_worktrees(git_dir)?
        .into_iter()
        .find(|entry| entry.branch.as_deref() == Some(branch)))
}

/// The worktree git reports for `branch`, wherever it lives — including a
/// prunable registration whose directory is gone. `None` when the bare clone
/// is absent or no worktree is on `branch`.
///
/// # Errors
///
/// Returns [`Error`] if the clone's existence cannot be checked or git
/// cannot list its worktrees.
pub fn lookup_worktree(
    git: &impl Git,
    bare: &Utf8Path,
    branch: &str,
) -> Result<Option<WorktreeEntry>, Error> {
    if crate::infra::fs::is_dir(bare)? {
        resolve_worktree(git, bare, branch)
    } else {
        Ok(None)
    }
}

/// Remove `entry` from the bare repository at `bare`: a live worktree is
/// removed, a prunable registration is pruned.
///
/// # Errors
///
/// Returns [`Error`] if git cannot remove or prune it.
pub fn remove_worktree_entry(
    git: &impl Git,
    bare: &Utf8Path,
    entry: &WorktreeEntry,
) -> Result<(), Error> {
    if entry.prunable {
        git.prune_worktrees(bare)
    } else {
        git.remove_worktree(bare, &entry.path)
    }
}

/// Whether `path` is inside a git work tree, its own or an enclosing one.
///
/// Asks `git rev-parse` rather than looking for `.git`, so a hall nested in a
/// containing repository counts and a `.git` file (a linked worktree) is not
/// missed. A missing `git` binary or an unreadable path answers `false`.
#[must_use]
pub fn inside_work_tree(path: &Utf8Path) -> bool {
    let command = exec::git()
        .args(["rev-parse", "--is-inside-work-tree"])
        .cwd(path);
    crate::infra::proc::capture(&command)
        .is_ok_and(|out| out.success() && out.stdout.trim() == "true")
}

/// The production [`Git`]: `git2` for reads, the `git` binary for mutations.
///
/// A unit struct with no configuration. Everything that varies — which
/// repository, which branch — is an argument, so one value serves the whole
/// process.
#[derive(Debug, Clone, Copy, Default)]
pub struct System;

impl Git for System {
    fn target_state(&self, path: &Utf8Path) -> Result<TargetState, Error> {
        read::target_state(path)
    }

    fn head_branch(&self, git_dir: &Utf8Path) -> Result<String, Error> {
        read::head_branch(git_dir)
    }

    fn worktree_git_dir(&self, path: &Utf8Path) -> Result<Utf8PathBuf, Error> {
        read::worktree_git_dir(path)
    }

    fn clone_bare(&self, url: &str, dest: &Utf8Path) -> Result<(), Error> {
        exec::clone_bare(url, dest)
    }

    fn clone_bare_prefixed(&self, url: &str, dest: &Utf8Path, prefix: &str) -> Result<(), Error> {
        exec::clone_bare_prefixed(url, dest, prefix)
    }

    fn ensure_remote_tracking(&self, git_dir: &Utf8Path) -> Result<(), Error> {
        exec::ensure_remote_tracking(git_dir)
    }

    fn protect_default_branch(
        &self,
        git_dir: &Utf8Path,
        default_worktree: &Utf8Path,
        default_branch: &str,
    ) -> Result<protect::Protection, Error> {
        protect::protect_default_branch(git_dir, default_worktree, default_branch)
    }

    fn add_worktree(&self, git_dir: &Utf8Path, dest: &Utf8Path, branch: &str) -> Result<(), Error> {
        exec::add_worktree(git_dir, dest, branch)
    }

    fn fetch(&self, git_dir: &Utf8Path) -> Result<(), Error> {
        exec::fetch(git_dir)
    }

    fn list_branches(&self, git_dir: &Utf8Path) -> Result<Vec<String>, Error> {
        read::list_branches(git_dir)
    }

    fn create_branch_and_worktree(
        &self,
        git_dir: &Utf8Path,
        branch: &str,
        from_branch: &str,
        dest: &Utf8Path,
    ) -> Result<(), Error> {
        exec::create_branch_and_worktree(git_dir, branch, from_branch, dest)
    }

    fn fetch_branch(&self, worktree: &Utf8Path, branch: &str) -> Result<(), Error> {
        exec::fetch_branch(worktree, branch)
    }

    fn fast_forward(&self, worktree: &Utf8Path) -> Result<(), Error> {
        exec::fast_forward(worktree)
    }

    fn switch_branch(&self, worktree: &Utf8Path, branch: &str) -> Result<(), Error> {
        exec::switch_branch(worktree, branch)
    }

    fn remove_worktree(&self, git_dir: &Utf8Path, dest: &Utf8Path) -> Result<(), Error> {
        exec::remove_worktree(git_dir, dest)
    }

    fn add_detached_worktree(
        &self,
        git_dir: &Utf8Path,
        dest: &Utf8Path,
        revision: &str,
    ) -> Result<(), Error> {
        exec::add_detached_worktree(git_dir, dest, revision)
    }

    fn create_branch(&self, git_dir: &Utf8Path, branch: &str, revision: &str) -> Result<(), Error> {
        exec::create_branch(git_dir, branch, revision)
    }

    fn delete_branch(&self, git_dir: &Utf8Path, branch: &str) -> Result<(), Error> {
        exec::delete_branch(git_dir, branch)
    }

    fn merge_no_ff(&self, worktree: &Utf8Path, source: &str, message: &str) -> Result<(), Error> {
        exec::merge_no_ff(worktree, source, message)
    }

    fn squash_merge(&self, worktree: &Utf8Path, source: &str, message: &str) -> Result<(), Error> {
        exec::squash_merge(worktree, source, message)
    }

    fn fast_forward_to(&self, worktree: &Utf8Path, revision: &str) -> Result<(), Error> {
        exec::fast_forward_to(worktree, revision)
    }

    fn worktree_dirty(&self, path: &Utf8Path) -> Result<bool, Error> {
        exec::worktree_dirty(path)
    }

    fn diff_worktree(&self, path: &Utf8Path) -> Result<String, Error> {
        exec::diff_worktree(path)
    }

    fn changed_paths(&self, path: &Utf8Path) -> Result<Vec<Utf8PathBuf>, Error> {
        exec::changed_paths(path)
    }

    fn head_commit(&self, path: &Utf8Path) -> Result<String, Error> {
        exec::head_commit(path)
    }

    fn paths_committed_since(
        &self,
        path: &Utf8Path,
        since: &str,
    ) -> Result<Vec<Utf8PathBuf>, Error> {
        exec::paths_committed_since(path, since)
    }

    fn path_at_commit(
        &self,
        worktree: &Utf8Path,
        commit: &str,
        path: &Utf8Path,
    ) -> Result<Option<BlobEvidence>, Error> {
        read::path_at_commit(worktree, commit, path)
    }

    fn commits_ahead(&self, git_dir: &Utf8Path, base: &str, branch: &str) -> Result<u64, Error> {
        exec::commits_ahead(git_dir, base, branch)
    }

    fn is_ancestor(
        &self,
        git_dir: &Utf8Path,
        ancestor: &str,
        descendant: &str,
    ) -> Result<bool, Error> {
        read::is_ancestor(git_dir, ancestor, descendant)
    }

    fn divergence(
        &self,
        git_dir: &Utf8Path,
        local: &str,
        remote: &str,
    ) -> Result<Divergence, Error> {
        read::divergence(git_dir, local, remote)
    }

    fn merge_base(&self, git_dir: &Utf8Path, a: &str, b: &str) -> Result<String, Error> {
        read::merge_base(git_dir, a, b)
    }

    fn commit_patch_id(&self, worktree: &Utf8Path, commit: &str) -> Result<String, Error> {
        exec::commit_patch_id(worktree, commit)
    }

    fn diff_patch_id(&self, worktree: &Utf8Path, base: &str, tip: &str) -> Result<String, Error> {
        exec::diff_patch_id(worktree, base, tip)
    }

    fn reset_hard(&self, worktree: &Utf8Path, revision: &str) -> Result<(), Error> {
        exec::reset_hard(worktree, revision)
    }

    fn revision_commit(&self, git_dir: &Utf8Path, revision: &str) -> Result<String, Error> {
        read::revision_commit(git_dir, revision)
    }

    fn remote_branch_tip(
        &self,
        git_dir: &Utf8Path,
        remote: &str,
        branch: &str,
    ) -> Result<Option<String>, Error> {
        exec::remote_branch_tip(git_dir, remote, branch)
    }

    fn push(&self, git_dir: &Utf8Path, remote: &str, from: &str, to: &str) -> Result<(), Error> {
        exec::push(git_dir, remote, from, to)
    }

    fn rebase_branch(&self, worktree: &Utf8Path, branch: &str) -> Result<(), Error> {
        exec::rebase_branch(worktree, branch)
    }

    fn abort_rebase(&self, worktree: &Utf8Path) -> Result<(), Error> {
        exec::abort_rebase(worktree)
    }

    fn rename_branch(&self, git_dir: &Utf8Path, from: &str, to: &str) -> Result<(), Error> {
        exec::rename_branch(git_dir, from, to)
    }

    fn move_worktree(
        &self,
        git_dir: &Utf8Path,
        from: &Utf8Path,
        to: &Utf8Path,
    ) -> Result<(), Error> {
        exec::move_worktree(git_dir, from, to)
    }

    fn publish_remote_branch(
        &self,
        git_dir: &Utf8Path,
        remote: &str,
        branch: &str,
        at: &str,
    ) -> Result<(), Error> {
        exec::publish_remote_branch(git_dir, remote, branch, at)
    }

    fn delete_remote_branch(
        &self,
        git_dir: &Utf8Path,
        remote: &str,
        branch: &str,
        expected_tip: &str,
    ) -> Result<(), Error> {
        exec::delete_remote_branch(git_dir, remote, branch, expected_tip)
    }
    fn is_path_ignored(&self, worktree: &Utf8Path, path: &Utf8Path) -> Result<bool, Error> {
        read::is_path_ignored(worktree, path)
    }

    fn diff_worktree_files(
        &self,
        worktree: &Utf8Path,
        since_commit: Option<&str>,
    ) -> Result<WorktreeDiff, Error> {
        read::diff_worktree_files(worktree, since_commit)
    }

    fn tracked_files(&self, worktree: &Utf8Path) -> Result<Vec<Utf8PathBuf>, Error> {
        read::tracked_files(worktree)
    }
}

#[cfg(test)]
#[path = "../../tests/unit/git/mod.rs"]
mod tests;
