//! The status reads of [`Git`](crate::git::Git): what is at a path and the
//! state of a repository, its worktrees and their files, read without changing
//! them.
//!
//! One trait split across files by macro, not by supertrait: `git_status_methods!`
//! expands to these methods inside `trait Git` in `mod.rs`, and
//! `system_status_methods!` to [`System`](crate::git::System)'s implementation of
//! them inside `impl Git for System`. Supertraits would need every caller that
//! names a concrete `System` to import the sub-trait providing each method.

macro_rules! git_status_methods {
    () => {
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

        /// Every local branch in `git_dir`, without the `refs/heads/` prefix.
        ///
        /// # Errors
        ///
        /// Returns [`Error`] if `git_dir` is not a git repository or its refs cannot be read.
        fn list_branches(&self, git_dir: &Utf8Path) -> Result<Vec<String>, Error>;

        /// List branches for a destructive safety check, including a refusal
        /// when a branch name cannot be read as UTF-8.
        ///
        /// # Errors
        ///
        /// Returns [`Error`] when the complete branch list cannot be read.
        fn list_branches_strict(&self, git_dir: &Utf8Path) -> Result<Vec<String>, Error> {
            read::list_branches_strict(git_dir)
        }

        /// Whether the bare clone has a stash.
        ///
        /// # Errors
        ///
        /// Returns [`Error`] if the clone’s refs cannot be inspected.
        fn has_stash(&self, git_dir: &Utf8Path) -> Result<bool, Error> {
            Err(Error::refused_without_command(
                Some(git_dir),
                format!("inspect stash in {git_dir}"),
                "stash inspection is unavailable",
            ))
        }

        /// Local tag ref names and their raw object IDs.
        ///
        /// # Errors
        ///
        /// Returns [`Error`] if the clone’s tags cannot be inspected.
        fn local_tags(&self, git_dir: &Utf8Path) -> Result<Vec<(String, String)>, Error> {
            Err(Error::refused_without_command(
                Some(git_dir),
                format!("inspect tags in {git_dir}"),
                "tag inspection is unavailable",
            ))
        }

        /// Every remote-tracking branch of `origin` in `git_dir`, without the
        /// `refs/remotes/origin/` prefix, sorted lexically.
        ///
        /// # Errors
        ///
        /// Returns [`Error`] if `git_dir` is not a git repository or its refs cannot be read.
        fn list_origin_branches(&self, git_dir: &Utf8Path) -> Result<Vec<String>, Error> {
            read::list_origin_branches(git_dir)
        }

        /// Every worktree registered with the bare repository at `git_dir`.
        ///
        /// # Errors
        ///
        /// Returns [`Error`] if git cannot list the worktrees.
        fn list_worktrees(&self, git_dir: &Utf8Path) -> Result<Vec<WorktreeEntry>, Error> {
            exec::list_worktrees(git_dir)
        }

        /// Whether the worktree at `path` has uncommitted changes — tracked or
        /// untracked. Empty `git status --porcelain` output means clean.
        ///
        /// # Errors
        ///
        /// Returns [`Error`] if `git status` cannot be run at `path`.
        fn worktree_dirty(&self, path: &Utf8Path) -> Result<bool, Error>;

        /// Whether the index contains paths that Git status can hide.
        ///
        /// # Errors
        ///
        /// Returns [`Error`] if the index cannot be inspected.
        fn has_hidden_index_entries(&self, path: &Utf8Path) -> Result<bool, Error> {
            exec::has_hidden_index_entries(path)
        }

        /// Whether a rebase is in progress in the worktree at `path`.
        ///
        /// # Errors
        ///
        /// Never returns [`Error`]; kept fallible to match this trait's other read operations.
        fn is_rebase_in_progress(&self, path: &Utf8Path) -> Result<bool, Error> {
            Ok(read::is_rebase_in_progress(path))
        }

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
    };
}

macro_rules! system_status_methods {
    () => {
        fn target_state(&self, path: &Utf8Path) -> Result<TargetState, Error> {
            read::target_state(path)
        }

        fn head_branch(&self, git_dir: &Utf8Path) -> Result<String, Error> {
            read::head_branch(git_dir)
        }

        fn worktree_git_dir(&self, path: &Utf8Path) -> Result<Utf8PathBuf, Error> {
            read::worktree_git_dir(path)
        }

        fn list_branches(&self, git_dir: &Utf8Path) -> Result<Vec<String>, Error> {
            read::list_branches(git_dir)
        }

        fn has_stash(&self, git_dir: &Utf8Path) -> Result<bool, Error> {
            exec::has_stash(git_dir)
        }

        fn local_tags(&self, git_dir: &Utf8Path) -> Result<Vec<(String, String)>, Error> {
            exec::local_tags(git_dir)
        }

        fn worktree_dirty(&self, path: &Utf8Path) -> Result<bool, Error> {
            exec::worktree_dirty(path)
        }

        fn changed_paths(&self, path: &Utf8Path) -> Result<Vec<Utf8PathBuf>, Error> {
            exec::changed_paths(path)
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
    };
}
