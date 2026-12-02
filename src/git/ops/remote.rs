//! The remote operations of [`Git`](crate::git::Git): clone, fetch, push, and
//! the questions only the remote can answer.
//!
//! One trait split across files by macro, not by supertrait: `git_remote_methods!`
//! expands to these methods inside `trait Git` in `mod.rs`, and
//! `system_remote_methods!` to [`System`](crate::git::System)'s implementation of
//! them inside `impl Git for System`. Supertraits would need every caller that
//! names a concrete `System` to import the sub-trait providing each method.

macro_rules! git_remote_methods {
    () => {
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
        fn clone_bare_prefixed(
            &self,
            url: &str,
            dest: &Utf8Path,
            prefix: &str,
        ) -> Result<(), Error> {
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

        /// Fetch from the remote configured in `git_dir`, pruning deleted
        /// refs. `Ok(())` means the fetch completed — with `--quiet`, a
        /// no-op fetch is indistinguishable from one that pulled new commits,
        /// and that is fine: the exit code is the answer.
        ///
        /// # Errors
        ///
        /// Returns [`Error`] if the remote cannot be reached or the fetch fails.
        fn fetch(&self, git_dir: &Utf8Path) -> Result<(), Error>;

        /// Fetch the single commit `oid` from `origin` into `git_dir`'s object
        /// store, moving no ref. For a commit the forge created (a merge from
        /// "Update branch") that no local fetch has seen.
        ///
        /// The default refuses, for implementations that never reach a remote.
        ///
        /// # Errors
        ///
        /// Returns [`Error`] if the remote cannot be reached or does not serve `oid`.
        fn fetch_commit(&self, git_dir: &Utf8Path, oid: &str) -> Result<(), Error> {
            Err(Error::Refused {
                command: format!("git --git-dir {git_dir} fetch origin {oid}"),
                detail: "fetching a single commit is not supported".to_owned(),
            })
        }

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
        fn push(&self, git_dir: &Utf8Path, remote: &str, from: &str, to: &str)
        -> Result<(), Error>;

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
    };
}

macro_rules! system_remote_methods {
    () => {
        fn clone_bare(&self, url: &str, dest: &Utf8Path) -> Result<(), Error> {
            exec::clone_bare(url, dest)
        }

        fn clone_bare_prefixed(
            &self,
            url: &str,
            dest: &Utf8Path,
            prefix: &str,
        ) -> Result<(), Error> {
            exec::clone_bare_prefixed(url, dest, prefix)
        }

        fn ensure_remote_tracking(&self, git_dir: &Utf8Path) -> Result<(), Error> {
            exec::ensure_remote_tracking(git_dir)
        }

        fn fetch(&self, git_dir: &Utf8Path) -> Result<(), Error> {
            exec::fetch(git_dir)
        }

        fn fetch_commit(&self, git_dir: &Utf8Path, oid: &str) -> Result<(), Error> {
            exec::fetch_commit(git_dir, oid)
        }

        fn fetch_branch(&self, worktree: &Utf8Path, branch: &str) -> Result<(), Error> {
            exec::fetch_branch(worktree, branch)
        }

        fn remote_branch_tip(
            &self,
            git_dir: &Utf8Path,
            remote: &str,
            branch: &str,
        ) -> Result<Option<String>, Error> {
            exec::remote_branch_tip(git_dir, remote, branch)
        }

        fn push(
            &self,
            git_dir: &Utf8Path,
            remote: &str,
            from: &str,
            to: &str,
        ) -> Result<(), Error> {
            exec::push(git_dir, remote, from, to)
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
    };
}
