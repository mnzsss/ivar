//! The history reads of [`Git`](crate::git::Git): commits, revisions and how
//! they relate, read without changing anything.
//!
//! One trait split across files by macro, not by supertrait: `git_history_methods!`
//! expands to these methods inside `trait Git` in `mod.rs`, and
//! `system_history_methods!` to [`System`](crate::git::System)'s implementation of
//! them inside `impl Git for System`. Supertraits would need every caller that
//! names a concrete `System` to import the sub-trait providing each method.

macro_rules! git_history_methods {
    () => {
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
        fn commits_ahead(&self, git_dir: &Utf8Path, base: &str, branch: &str)
        -> Result<u64, Error>;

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
        fn diff_patch_id(
            &self,
            worktree: &Utf8Path,
            base: &str,
            tip: &str,
        ) -> Result<String, Error>;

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

        /// Resolve a fully qualified reference to a commit ID by its exact name.
        ///
        /// # Errors
        ///
        /// Returns an error if the repository or reference cannot be read or
        /// the reference does not point to a commit.
        fn ref_commit(&self, git_dir: &Utf8Path, reference: &str) -> Result<String, Error> {
            read::ref_commit(git_dir, reference)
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
    };
}

macro_rules! system_history_methods {
    () => {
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

        fn commits_ahead(
            &self,
            git_dir: &Utf8Path,
            base: &str,
            branch: &str,
        ) -> Result<u64, Error> {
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

        fn diff_patch_id(
            &self,
            worktree: &Utf8Path,
            base: &str,
            tip: &str,
        ) -> Result<String, Error> {
            exec::diff_patch_id(worktree, base, tip)
        }

        fn revision_commit(&self, git_dir: &Utf8Path, revision: &str) -> Result<String, Error> {
            read::revision_commit(git_dir, revision)
        }
    };
}
