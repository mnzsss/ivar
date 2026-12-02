//! Feature snapshots: commits built from files outside any worktree index, and
//! refs pushed, fetched, listed and deleted by full name with explicit leases.
//!
//! Every build and restore runs against a temporary `GIT_INDEX_FILE`, so the
//! hall's own index and `HEAD` are never written: the snapshot is an object in
//! the hall's store and a ref on its remote, never a commit on hall `main`.
//! The existing branch pushes (`push_with_lease`) cannot carry it, because they
//! map every destination through `refs/heads/*`.

use camino::{Utf8Path, Utf8PathBuf};

use crate::infra::{fs, proc};

use super::super::{Error, Git};
use super::remote::NETWORK_DEADLINE;
use super::{git, run, run_with_deadline};

/// Build, move and restore feature snapshot commits in the hall's repository.
pub(crate) trait FeatureRefs {
    /// Commit the `paths` of `source` that exist on disk, on top of `parent`.
    /// Returns `parent` unchanged when the tree equals the parent's tree.
    fn snapshot_commit(
        &self,
        hall: &Utf8Path,
        source: &Utf8Path,
        paths: &[&str],
        parent: Option<&str>,
        message: &str,
    ) -> Result<String, Error>;

    /// Set `refname` on `remote` to `sha`, only if the remote holds it at
    /// `expected`. `expected: None` means the ref must not exist.
    fn push_ref_with_lease(
        &self,
        hall: &Utf8Path,
        remote: &str,
        sha: &str,
        refname: &str,
        expected: Option<&str>,
    ) -> Result<(), Error>;

    /// Fetch `refname` from `remote`. `None` when the remote lacks it.
    fn fetch_ref(
        &self,
        hall: &Utf8Path,
        remote: &str,
        refname: &str,
    ) -> Result<Option<String>, Error>;

    /// Every `(refname, sha)` on `remote` matching `pattern`.
    fn list_remote_refs(
        &self,
        hall: &Utf8Path,
        remote: &str,
        pattern: &str,
    ) -> Result<Vec<(String, String)>, Error>;

    /// Delete `refname` on `remote`, only if it is still at `expected`.
    fn delete_remote_ref(
        &self,
        hall: &Utf8Path,
        remote: &str,
        refname: &str,
        expected: &str,
    ) -> Result<(), Error>;

    /// Write the files of snapshot `sha` under `dest`.
    fn restore_snapshot(&self, hall: &Utf8Path, sha: &str, dest: &Utf8Path) -> Result<(), Error>;

    /// Whether `paths` of `source` hold exactly the tree of commit `sha`.
    fn snapshot_tree_matches(
        &self,
        hall: &Utf8Path,
        source: &Utf8Path,
        paths: &[&str],
        sha: &str,
    ) -> Result<bool, Error>;

    /// The committer time of `sha`, in seconds since the epoch.
    fn commit_time(&self, hall: &Utf8Path, sha: &str) -> Result<i64, Error>;

    /// The tree id a snapshot of `paths` of `source` would have now, written
    /// to the object store through a temporary index; no commit is made.
    fn portable_tree(
        &self,
        hall: &Utf8Path,
        source: &Utf8Path,
        paths: &[&str],
    ) -> Result<String, Error>;
}

// Every `Git` is `FeatureRefs`: the operations shell out through the free
// functions below and read no state of `self`, so a test fake passes for one.
// ponytail: blanket impl, so no fake can override these; split it into
// per-type impls when a test must fake a snapshot ref.
impl<G: Git + ?Sized> FeatureRefs for G {
    fn snapshot_commit(
        &self,
        hall: &Utf8Path,
        source: &Utf8Path,
        paths: &[&str],
        parent: Option<&str>,
        message: &str,
    ) -> Result<String, Error> {
        let tree = build_tree(hall, source, paths)?;
        if let Some(parent) = parent
            && tree_of(hall, parent)? == tree
        {
            return Ok(parent.to_owned());
        }
        let mut command = in_hall(hall).arg("commit-tree").arg(&tree);
        if let Some(parent) = parent {
            command = command.arg("-p").arg(parent);
        }
        Ok(run(&command.arg("-m").arg(message))?.trim().to_owned())
    }

    fn push_ref_with_lease(
        &self,
        hall: &Utf8Path,
        remote: &str,
        sha: &str,
        refname: &str,
        expected: Option<&str>,
    ) -> Result<(), Error> {
        run_with_deadline(
            &in_hall(hall)
                .arg("push")
                .arg(format!(
                    "--force-with-lease={refname}:{}",
                    expected.unwrap_or("")
                ))
                .arg(remote)
                .arg(format!("{sha}:{refname}")),
            NETWORK_DEADLINE,
        )?;
        Ok(())
    }

    fn fetch_ref(
        &self,
        hall: &Utf8Path,
        remote: &str,
        refname: &str,
    ) -> Result<Option<String>, Error> {
        // `ls-remote` matches patterns by tail, so the name is compared whole.
        let listed = self.list_remote_refs(hall, remote, refname)?;
        if !listed.iter().any(|(name, _)| name == refname) {
            return Ok(None);
        }
        let local = local_copy(refname);
        run_with_deadline(
            &in_hall(hall)
                .arg("fetch")
                .arg("--quiet")
                .arg(remote)
                .arg(format!("+{refname}:{local}")),
            NETWORK_DEADLINE,
        )?;
        let sha = run(&in_hall(hall).arg("rev-parse").arg("--verify").arg(&local))?;
        Ok(Some(sha.trim().to_owned()))
    }

    fn list_remote_refs(
        &self,
        hall: &Utf8Path,
        remote: &str,
        pattern: &str,
    ) -> Result<Vec<(String, String)>, Error> {
        // Plain `run`, not the deadline variant: that one interleaves stderr
        // into the stdout this parses. `remote_branch_tip` does the same.
        let stdout = run(&in_hall(hall).arg("ls-remote").arg(remote).arg(pattern))?;
        Ok(stdout
            .lines()
            .filter_map(|line| {
                let (sha, name) = line.split_once('\t')?;
                Some((name.to_owned(), sha.to_owned()))
            })
            .collect())
    }

    fn delete_remote_ref(
        &self,
        hall: &Utf8Path,
        remote: &str,
        refname: &str,
        expected: &str,
    ) -> Result<(), Error> {
        run_with_deadline(
            &in_hall(hall)
                .arg("push")
                .arg(format!("--force-with-lease={refname}:{expected}"))
                .arg(remote)
                .arg(format!(":{refname}")),
            NETWORK_DEADLINE,
        )?;
        Ok(())
    }

    fn restore_snapshot(&self, hall: &Utf8Path, sha: &str, dest: &Utf8Path) -> Result<(), Error> {
        fs::ensure_dir(dest)?;
        let (_index_dir, index) = temp_index()?;
        run(&in_hall(hall)
            .env("GIT_INDEX_FILE", index.as_str())
            .arg("read-tree")
            .arg(sha))?;
        run(&in_hall(hall)
            .env("GIT_INDEX_FILE", index.as_str())
            .arg("--work-tree")
            .arg(dest.as_str())
            .arg("checkout-index")
            .arg("--all")
            .arg("--force")
            .arg(format!("--prefix={dest}/")))?;
        Ok(())
    }

    fn snapshot_tree_matches(
        &self,
        hall: &Utf8Path,
        source: &Utf8Path,
        paths: &[&str],
        sha: &str,
    ) -> Result<bool, Error> {
        Ok(build_tree(hall, source, paths)? == tree_of(hall, sha)?)
    }

    fn commit_time(&self, hall: &Utf8Path, sha: &str) -> Result<i64, Error> {
        let command = in_hall(hall)
            .arg("show")
            .arg("-s")
            .arg("--format=%ct")
            .arg(sha);
        let stdout = run(&command)?;
        stdout.trim().parse().map_err(|_| Error::Refused {
            command: command.display(),
            detail: format!("not a commit time: `{}`", stdout.trim()),
        })
    }

    fn portable_tree(
        &self,
        hall: &Utf8Path,
        source: &Utf8Path,
        paths: &[&str],
    ) -> Result<String, Error> {
        build_tree(hall, source, paths)
    }
}

/// `git --git-dir <hall>/.git`, with the module's fail-fast environment and
/// no line-ending conversion, so a snapshot holds and restores the bytes as
/// written whatever the hall's `core.autocrlf`.
fn in_hall(hall: &Utf8Path) -> proc::Command {
    git()
        .args(["-c", "core.autocrlf=false", "-c", "core.safecrlf=false"])
        .arg("--git-dir")
        .arg(hall.join(".git").as_str())
}

/// The tree of the `paths` of `source` that exist, written through a
/// temporary index. `--force` so no ignore rule (the hall's, or the user's
/// global one) can silently drop a portable file; the working directory is
/// `source`, so pathspecs resolve from its top. Each path is `:(literal)`, so
/// a name is never read as a glob, and `*.lock` is excluded at any depth: a
/// lock (`execution/run.json.lock`) is this machine's plumbing.
fn build_tree(hall: &Utf8Path, source: &Utf8Path, paths: &[&str]) -> Result<String, Error> {
    let (_index_dir, index) = temp_index()?;
    let mut present = Vec::new();
    for path in paths {
        if fs::exists(&source.join(path))? {
            present.push(format!(":(literal){path}"));
        }
    }
    if !present.is_empty() {
        run(&in_hall(hall)
            .cwd(source)
            .env("GIT_INDEX_FILE", index.as_str())
            .arg("--work-tree")
            .arg(source.as_str())
            .arg("add")
            .arg("--force")
            .arg("--")
            .args(present)
            .arg(":(exclude)*.lock"))?;
    }
    let tree = run(&in_hall(hall)
        .env("GIT_INDEX_FILE", index.as_str())
        .arg("write-tree"))?;
    Ok(tree.trim().to_owned())
}

fn tree_of(hall: &Utf8Path, sha: &str) -> Result<String, Error> {
    let tree = run(&in_hall(hall)
        .arg("rev-parse")
        .arg(format!("{sha}^{{tree}}")))?;
    Ok(tree.trim().to_owned())
}

/// A fresh, not-yet-existing index path. The directory is returned so the
/// caller keeps it alive for as long as git uses the index.
fn temp_index() -> Result<(tempfile::TempDir, Utf8PathBuf), Error> {
    let refused = |detail: String| Error::Refused {
        command: "git (temporary index)".to_owned(),
        detail,
    };
    let dir = tempfile::TempDir::new()
        .map_err(|source| refused(format!("could not create a temporary index: {source}")))?;
    let index = Utf8PathBuf::from_path_buf(dir.path().join("index"))
        .map_err(|_| refused("the temporary index path is not valid UTF-8".to_owned()))?;
    Ok((dir, index))
}

/// Where a fetched snapshot ref is kept locally: `refs/ivar/features/<f>`
/// becomes `refs/ivar/remote/features/<f>`, a namespace nothing pushes.
fn local_copy(refname: &str) -> String {
    let rest = refname
        .strip_prefix("refs/ivar/")
        .or_else(|| refname.strip_prefix("refs/"))
        .unwrap_or(refname);
    format!("refs/ivar/remote/{rest}")
}

#[cfg(test)]
#[path = "../../../tests/unit/git/snapshot.rs"]
mod tests;
