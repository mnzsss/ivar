//! The local mutations of [`Git`](crate::git::Git): branches, worktrees,
//! merges, rebases and commits in a repository on this machine. Nothing here
//! reaches a remote.
//!
//! One trait split across files by macro, not by supertrait: `git_write_methods!`
//! expands to these methods inside `trait Git` in `mod.rs`, and
//! `system_write_methods!` to [`System`](crate::git::System)'s implementation of
//! them inside `impl Git for System`. Supertraits would need every caller that
//! names a concrete `System` to import the sub-trait providing each method.

macro_rules! git_write_methods {
    () => {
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
        fn add_worktree(
            &self,
            git_dir: &Utf8Path,
            dest: &Utf8Path,
            branch: &str,
        ) -> Result<(), Error>;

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

        /// Create `branch` at `revision` in the repository at `git_dir`, without
        /// checking it out. Integration uses it for the temporary
        /// `ivar-integrate/<feature>/<repo>` branch of a rebase; promotion uses it
        /// to adopt a branch only the remote has, at its remote-tracking tip.
        ///
        /// # Errors
        ///
        /// Returns [`Error`] if `revision` does not exist or `branch` already exists.
        fn create_branch(
            &self,
            git_dir: &Utf8Path,
            branch: &str,
            revision: &str,
        ) -> Result<(), Error>;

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
        fn merge_no_ff(
            &self,
            worktree: &Utf8Path,
            source: &str,
            message: &str,
        ) -> Result<(), Error>;

        /// `git -C <worktree> merge --squash <source>` followed by
        /// `git commit -m <message>` — the squash strategy's two steps.
        ///
        /// # Errors
        ///
        /// Returns [`Error`] if the squash merge or the following commit fails, e.g. on a conflict.
        fn squash_merge(
            &self,
            worktree: &Utf8Path,
            source: &str,
            message: &str,
        ) -> Result<(), Error>;

        /// `git -C <worktree> merge --ff-only --no-autostash <revision>` —
        /// advance the checked-out branch and its files to `revision`. Refuses
        /// when the branch diverged or an edited file would be replaced.
        ///
        /// # Errors
        ///
        /// Returns [`Error`] if the branch cannot be fast-forwarded to `revision`.
        fn fast_forward_to(&self, worktree: &Utf8Path, revision: &str) -> Result<(), Error>;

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

        /// Replay the worktree's commits beyond `upstream` onto `onto`.
        ///
        /// # Errors
        ///
        /// Returns [`Error::Refused`] if the rebase conflicts or otherwise fails.
        fn rebase_branch_onto(
            &self,
            worktree: &Utf8Path,
            onto: &str,
            upstream: &str,
        ) -> Result<(), Error> {
            exec::rebase_branch_onto(worktree, onto, upstream)
        }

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

        /// Commit the changes to `paths` — and only those — in the worktree at
        /// `worktree`, with `message`.
        ///
        /// `paths` are worktree-relative. A path that is absolute or leaves the
        /// worktree, that `.gitignore` ignores (and neither the index nor `HEAD`
        /// has), or that git has never seen and no longer exists, is dropped
        /// rather than committed or refused. What the user staged for any
        /// *other* path stays staged, and is not part of this commit.
        ///
        /// A file taken out of the index, still on disk and ignored, is committed
        /// as removed, in a commit of its own made before the one for the other
        /// changes. So one call may make two commits with `message`. An index
        /// entry for a path that on disk equals the last commit goes back to
        /// that commit, except a new file staged with its content.
        ///
        /// Runs the repository's hooks, for each commit. A refusal, by a hook or
        /// otherwise, is an [`Error::Refused`] carrying git's output. It leaves
        /// no commit of this call: a removal commit already made is taken off
        /// the branch. Index entries that went back to the last commit stay so.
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
    };
}

macro_rules! system_write_methods {
    () => {
        fn protect_default_branch(
            &self,
            git_dir: &Utf8Path,
            default_worktree: &Utf8Path,
            default_branch: &str,
        ) -> Result<protect::Protection, Error> {
            protect::protect_default_branch(git_dir, default_worktree, default_branch)
        }

        fn add_worktree(
            &self,
            git_dir: &Utf8Path,
            dest: &Utf8Path,
            branch: &str,
        ) -> Result<(), Error> {
            exec::add_worktree(git_dir, dest, branch)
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

        fn create_branch(
            &self,
            git_dir: &Utf8Path,
            branch: &str,
            revision: &str,
        ) -> Result<(), Error> {
            exec::create_branch(git_dir, branch, revision)
        }

        fn delete_branch(&self, git_dir: &Utf8Path, branch: &str) -> Result<(), Error> {
            exec::delete_branch(git_dir, branch)
        }

        fn merge_no_ff(
            &self,
            worktree: &Utf8Path,
            source: &str,
            message: &str,
        ) -> Result<(), Error> {
            exec::merge_no_ff(worktree, source, message)
        }

        fn squash_merge(
            &self,
            worktree: &Utf8Path,
            source: &str,
            message: &str,
        ) -> Result<(), Error> {
            exec::squash_merge(worktree, source, message)
        }

        fn fast_forward_to(&self, worktree: &Utf8Path, revision: &str) -> Result<(), Error> {
            exec::fast_forward_to(worktree, revision)
        }

        fn reset_hard(&self, worktree: &Utf8Path, revision: &str) -> Result<(), Error> {
            exec::reset_hard(worktree, revision)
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
    };
}
