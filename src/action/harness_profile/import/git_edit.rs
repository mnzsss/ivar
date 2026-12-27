//! Reviewed, local-only writes to the editable clone.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::process::{Command, Stdio};

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};

use super::{Edits, Preview, blocked};
use crate::domain::harness_profile::{
    BLOB_LIMIT, Instructions, MANIFEST_LIMIT, MANIFEST_PATH, SessionStart,
};
use crate::error::Failure;
use crate::store::harness_profile::{Pinned, git};

pub(super) fn unlinked() -> Failure {
    blocked(
        "profile.unlinked",
        "profile import requires a linked global Git clone",
    )
}

pub(super) fn checked_branch(repo: &Utf8Path) -> Result<String, Failure> {
    if !git(repo)
        .args(["remote", "get-url", "origin"])
        .output()
        .is_ok_and(|out| out.status.success() && !out.stdout.is_empty())
    {
        return Err(unlinked());
    }
    let branch = current_branch(repo)?;
    check_clean(repo)?;
    Ok(branch)
}

fn current_branch(repo: &Utf8Path) -> Result<String, Failure> {
    let detached = || {
        blocked(
            "profile.detached",
            "profile import requires a checked-out branch",
        )
    };
    let branch = run_git(
        git(repo).args(["symbolic-ref", "--quiet", "HEAD"]),
        None,
        "read the current branch",
    )
    .map_err(|_| detached())?;
    if !branch.starts_with("refs/heads/") {
        return Err(detached());
    }
    Ok(branch)
}

fn check_clean(repo: &Utf8Path) -> Result<(), Failure> {
    let staged = run_git(
        git(repo).args([
            "diff",
            "--cached",
            "--name-only",
            "--no-ext-diff",
            "--ita-visible-in-index",
            "-z",
        ]),
        None,
        "inspect the Git index",
    )?;
    let profile = run_git(
        worktree_git(repo)?.args([
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignored",
            "--",
            "profile/",
        ]),
        None,
        "inspect the profile paths",
    )?;
    if !staged.is_empty() || !profile.is_empty() || hidden_index_entries(repo)? {
        return Err(blocked(
            "profile.dirty",
            "profile import requires a clean index and clean profile paths",
        ));
    }
    Ok(())
}

fn hidden_index_entries(repo: &Utf8Path) -> Result<bool, Failure> {
    let flags = run_git(
        git(repo).args(["ls-files", "-v", "-z", "--", "profile/"]),
        None,
        "inspect Git index flags",
    )?;
    Ok(flags
        .split('\0')
        .filter_map(|entry| entry.bytes().next())
        .any(|flag| flag.is_ascii_lowercase() || flag == b'S'))
}

// Git attributes may select an external filter even during a status check.
fn worktree_git(repo: &Utf8Path) -> Result<Command, Failure> {
    let inspect = || blocked("profile.git", "could not inspect Git worktree filters");
    let output = git(repo)
        .args([
            "config",
            "--null",
            "--name-only",
            "--get-regexp",
            r"^filter\..*\.(clean|smudge|process|required)$",
        ])
        .output()
        .map_err(|_| inspect())?;
    if !output.status.success() && output.status.code() != Some(1) {
        return Err(inspect());
    }
    let names = std::str::from_utf8(&output.stdout).map_err(|_| inspect())?;
    let mut command = git(repo);
    for name in names.split_terminator('\0') {
        let value = if name.ends_with(".required") {
            "false"
        } else {
            ""
        };
        command.args(["-c", &format!("{name}={value}")]);
    }
    Ok(command)
}

fn run_git(
    command: &mut Command,
    input: Option<&[u8]>,
    operation: &str,
) -> Result<String, Failure> {
    git_output(
        command.stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        }),
        input,
        operation,
    )
}

fn git_output(
    command: &mut Command,
    input: Option<&[u8]>,
    operation: &str,
) -> Result<String, Failure> {
    let error = || Failure::blocked("profile.git", format!("could not {operation}"));
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| error())?;
    if let Some(input) = input {
        let result = child.stdin.take().ok_or_else(error)?.write_all(input);
        if result.is_err() {
            let _ = child.wait();
            return Err(error());
        }
    }
    let out = child.wait_with_output().map_err(|_| error())?;
    if !out.status.success() {
        return Err(error());
    }
    String::from_utf8(out.stdout)
        .map(|value| value.trim_end_matches('\n').to_owned())
        .map_err(|_| error())
}

pub(super) fn commit(
    repo: &Utf8Path,
    journal: &Utf8Path,
    preview: &Preview,
    edits: &Edits,
) -> Result<String, Failure> {
    let shadow = tempfile::tempdir()
        .map_err(|_| blocked("profile.git", "could not create a temporary Git index"))?;
    let index = shadow.path().join("index");
    let indexed = || {
        let mut command = git(repo);
        command.env("GIT_INDEX_FILE", &index);
        command
    };
    run_git(
        indexed().args(["read-tree", &preview.head]),
        None,
        "prepare the profile tree",
    )?;
    for (path, bytes) in edits {
        if let Some(bytes) = bytes {
            let oid = run_git(
                git(repo).args(["hash-object", "-w", "--stdin"]),
                Some(bytes),
                "store the profile blob",
            )?;
            run_git(
                indexed().args([
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    &format!("100644,{oid},{path}"),
                ]),
                None,
                "stage the profile blob",
            )?;
        } else {
            run_git(
                indexed().args(["update-index", "--force-remove", "--", path]),
                None,
                "remove the previous profile blob",
            )?;
        }
    }
    let tree = run_git(
        indexed().arg("write-tree"),
        None,
        "write the selected profile tree",
    )?;
    let oid = run_git(
        git(repo).args([
            "commit-tree",
            &tree,
            "-p",
            &preview.head,
            "--no-gpg-sign",
            "-m",
            "Export selected harness profile assets",
        ]),
        None,
        "create the local profile revision",
    )?;
    let branch = checked_branch(repo)?;
    let head = Pinned::open(repo, "HEAD")?.oid.to_string();
    if branch != preview.branch || head != preview.head {
        return Err(blocked(
            "profile.stale_preview",
            "Git HEAD changed; preview the selection again",
        ));
    }
    let transaction = Transaction {
        branch,
        old: head,
        new: oid,
    };
    let bytes = serde_json::to_vec(&transaction).map_err(|_| invalid_journal())?;
    crate::infra::fs::write_sensitive_atomic(journal, &bytes)?;
    {
        let index = IndexReservation::acquire(repo)?;
        if checked_branch(repo)? != transaction.branch
            || Pinned::open(repo, "HEAD")?.oid.to_string() != transaction.old
        {
            return Err(recovery_conflict());
        }
        let paths: Vec<_> = edits.keys().map(String::as_str).collect();
        index.write(
            repo,
            worktree_git(repo)?.args(["read-tree", "-m", &transaction.old, &transaction.new]),
            &paths,
        )?;
        advance(repo, &transaction).map_err(|_| super::recovery())?;
    }
    clear(journal)?;
    Ok(transaction.new)
}

/// Reserve Git's index while checkout commands write through a private index.
struct IndexReservation {
    owner: fs::File,
    lock: Utf8PathBuf,
}

impl IndexReservation {
    fn acquire(repo: &Utf8Path) -> Result<Self, Failure> {
        let git_dir = repo.join(".git");
        let marker = git_dir.join("ivar-profile-index");
        let lock = git_dir.join("index.lock");
        let owner = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed())
            .open(&marker)
            .map_err(|_| recovery_conflict())?;
        owner.try_lock().map_err(|_| recovery_conflict())?;
        if !owner.metadata().is_ok_and(|meta| meta.is_file()) {
            return Err(recovery_conflict());
        }
        // A surviving hard link identifies our reservation even if checkout
        // stopped before it could write anything to the private index.
        match fs::hard_link(marker, &lock) {
            Ok(()) => {}
            Err(error)
                if error.kind() == io::ErrorKind::AlreadyExists && same_file(&owner, &lock) => {}
            Err(_) => return Err(recovery_conflict()),
        }
        Ok(Self { owner, lock })
    }

    fn write(&self, repo: &Utf8Path, command: &mut Command, paths: &[&str]) -> Result<(), Failure> {
        let git_dir = self.lock.parent().ok_or_else(super::recovery)?;
        let workspace = tempfile::tempdir_in(git_dir).map_err(|_| super::recovery())?;
        let private = workspace.path().join("index");
        let index = git_dir.join("index");
        match fs::copy(&index, &private) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(super::recovery()),
        }
        // Git merges only files it knows are unchanged, and the index of an
        // earlier import or a restored backup does not say so.
        run_git(
            worktree_git(repo)?.env("GIT_INDEX_FILE", &private).args([
                "update-index",
                "-q",
                "--refresh",
            ]),
            None,
            "refresh the private index",
        )
        .map_err(|_| super::recovery())?;
        // These commands do not read stdin. Inheriting the locked descriptor
        // keeps the reservation live if Git outlasts the confirming process.
        let lease = self.owner.try_clone().map_err(|_| super::recovery())?;
        git_output(
            command.env("GIT_INDEX_FILE", &private).stdin(lease),
            None,
            "prepare the updated profile index",
        )
        .map_err(|_| super::recovery())?;
        let staged = run_git(
            git(repo)
                .env("GIT_INDEX_FILE", &private)
                .args(["ls-files", "-z", "--"])
                .args(paths),
            None,
            "find the files to check out",
        )
        .map_err(|_| super::recovery())?;
        let files: BTreeSet<_> = staged.split_terminator('\0').collect();
        let checkout = workspace.path().join("checkout");
        if !files.is_empty() {
            let lease = self.owner.try_clone().map_err(|_| super::recovery())?;
            git_output(
                worktree_git(repo)?
                    .env("GIT_INDEX_FILE", &private)
                    .stdin(lease)
                    .args(["checkout-index", "--ignore-skip-worktree-bits"])
                    .arg(format!("--prefix={}/", checkout.display()))
                    .arg("--")
                    .args(&files),
                None,
                "stage the editable profile files",
            )
            .map_err(|_| super::recovery())?;
        }
        if !same_file(&self.owner, &self.lock) {
            return Err(recovery_conflict());
        }
        // Every public path stays at either the old or new version so the
        // journal can recover after an interruption between any two renames.
        check_worktree_types(repo, paths)?;
        for path in paths {
            let destination = repo.join(path);
            if files.contains(path) {
                let parent = destination.parent().ok_or_else(super::recovery)?;
                fs::create_dir_all(parent).map_err(|_| super::recovery())?;
                fs::rename(checkout.join(path), destination).map_err(|_| super::recovery())?;
            } else {
                match fs::remove_file(destination) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(_) => return Err(super::recovery()),
                }
            }
        }
        fs::rename(private, index).map_err(|_| super::recovery())
    }
}

impl Drop for IndexReservation {
    fn drop(&mut self) {
        if same_file(&self.owner, &self.lock) {
            let _ = fs::remove_file(&self.lock);
        }
    }
}

fn same_file(file: &fs::File, path: &Utf8Path) -> bool {
    file.metadata()
        .and_then(|owner| {
            fs::symlink_metadata(path)
                .map(|entry| entry.dev() == owner.dev() && entry.ino() == owner.ino())
        })
        .unwrap_or(false)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Transaction {
    branch: String,
    old: String,
    new: String,
}

fn invalid_journal() -> Failure {
    blocked(
        "profile.invalid_journal",
        "could not read a valid profile recovery journal",
    )
}

fn recovery_conflict() -> Failure {
    blocked(
        "profile.recovery_conflict",
        "profile recovery found Git changes outside the interrupted import",
    )
}

fn advance(repo: &Utf8Path, transaction: &Transaction) -> Result<(), Failure> {
    run_git(
        git(repo).args([
            "update-ref",
            &transaction.branch,
            &transaction.new,
            &transaction.old,
        ]),
        None,
        "advance the profile branch",
    )?;
    Ok(())
}

fn clear(journal: &Utf8Path) -> Result<(), Failure> {
    fs::remove_file(journal).map_err(|_| super::recovery())
}

pub(super) fn recover(repo: &Utf8Path, journal: &Utf8Path) -> Result<String, Failure> {
    let mut bytes = Vec::new();
    fs::File::open(journal)
        .and_then(|file| file.take(4097).read_to_end(&mut bytes))
        .map_err(|_| invalid_journal())?;
    let transaction: Transaction = serde_json::from_slice(&bytes).map_err(|_| invalid_journal())?;
    let Transaction { branch, old, new } = &transaction;
    if bytes.len() > 4096
        || ![old, new]
            .iter()
            .all(|oid| crate::domain::skill::is_commit(oid))
    {
        return Err(invalid_journal());
    }
    let parent = run_git(
        git(repo).args(["rev-list", "--parents", "-n", "1", new]),
        None,
        "read the pending profile revision",
    )?;
    if parent != format!("{new} {old}") {
        return Err(invalid_journal());
    }
    let changed = run_git(
        git(repo).args([
            "diff-tree",
            "--no-commit-id",
            "--no-renames",
            "--name-only",
            "-r",
            "-z",
            old,
            new,
        ]),
        None,
        "read the pending profile paths",
    )?;
    let paths: Vec<_> = changed.split_terminator('\0').collect();
    if paths.is_empty()
        || !paths.iter().all(|&path| {
            path == MANIFEST_PATH
                || [
                    Instructions::Common,
                    Instructions::Claude,
                    Instructions::Codex,
                ]
                .iter()
                .any(|kind| kind.path() == path)
                || [SessionStart::Claude, SessionStart::Codex]
                    .iter()
                    .any(|kind| kind.path() == path)
        })
    {
        return Err(invalid_journal());
    }

    let index = IndexReservation::acquire(repo)?;
    let head = Pinned::open(repo, "HEAD")?.oid.to_string();
    if current_branch(repo)? != *branch || (head != *old && head != *new) {
        return Err(recovery_conflict());
    }
    if head == *old {
        if hidden_index_entries(repo)? {
            return Err(recovery_conflict());
        }
        check_worktree_types(repo, &paths)?;
        let before = Pinned::open(repo, old)?;
        let after = Pinned::open(repo, new)?;
        for path in &paths {
            let limit = if *path == MANIFEST_PATH {
                MANIFEST_LIMIT
            } else {
                BLOB_LIMIT
            };
            before
                .previous(path, limit)
                .map_err(|_| invalid_journal())?;
            after.previous(path, limit).map_err(|_| invalid_journal())?;
        }
        if index_matches(repo, new)? {
            if !dirty_paths(worktree_git(repo)?, &paths)?.is_empty() {
                return Err(recovery_conflict());
            }
        } else {
            if !index_matches(repo, old)? {
                return Err(recovery_conflict());
            }
            restore_partial_checkout(repo, &index, new, &paths)?;
        }
        advance(repo, &transaction)?;
    }
    drop(index);
    clear(journal)?;
    Ok(transaction.new)
}

fn check_worktree_types(repo: &Utf8Path, paths: &[&str]) -> Result<(), Failure> {
    check_worktree_type(repo, "profile", true)?;
    if paths.iter().any(|path| path.starts_with("profile/hooks/")) {
        check_worktree_type(repo, "profile/hooks", true)?;
    }
    for path in paths {
        check_worktree_type(repo, path, false)?;
    }
    Ok(())
}

fn check_worktree_type(repo: &Utf8Path, path: &str, directory: bool) -> Result<(), Failure> {
    match fs::symlink_metadata(repo.join(path)) {
        Ok(meta) if (directory && meta.is_dir()) || (!directory && meta.is_file()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(recovery_conflict()),
    }
}

fn index_matches(repo: &Utf8Path, oid: &str) -> Result<bool, Failure> {
    let staged = run_git(
        git(repo).args([
            "diff",
            "--cached",
            "--name-only",
            "--no-ext-diff",
            "--ita-visible-in-index",
            "-z",
            oid,
        ]),
        None,
        "inspect the Git index for profile recovery",
    )?;
    Ok(staged.is_empty())
}

fn dirty_paths(mut command: Command, paths: &[&str]) -> Result<BTreeSet<String>, Failure> {
    let status = run_git(
        command
            .args([
                "status",
                "--porcelain=v1",
                "-z",
                "--no-renames",
                "--untracked-files=all",
                "--ignored",
                "--",
            ])
            .args(paths),
        None,
        "inspect the editable profile paths for recovery",
    )?;
    status
        .split_terminator('\0')
        // The first status column compares the index to HEAD.
        .filter(|entry| entry.as_bytes().get(1) != Some(&b' '))
        .map(|entry| {
            // Skip the XY status columns and separator.
            let path = entry.get(3..).ok_or_else(recovery_conflict)?;
            if paths.contains(&path) {
                Ok(path.to_owned())
            } else {
                Err(recovery_conflict())
            }
        })
        .collect()
}

fn restore_partial_checkout(
    repo: &Utf8Path,
    reservation: &IndexReservation,
    new: &str,
    paths: &[&str],
) -> Result<(), Failure> {
    let shadow = tempfile::tempdir().map_err(|_| recovery_conflict())?;
    let index = shadow.path().join("index");
    run_git(
        git(repo)
            .env("GIT_INDEX_FILE", &index)
            .args(["read-tree", new]),
        None,
        "prepare the pending profile index",
    )?;
    // Compare with each tree independently of the actual staging state.
    let mut target = worktree_git(repo)?;
    target.env("GIT_INDEX_FILE", &index);
    let different_from_old = dirty_paths(worktree_git(repo)?, paths)?;
    let different_from_new = dirty_paths(target, paths)?;
    if !different_from_old.is_disjoint(&different_from_new) {
        return Err(recovery_conflict());
    }
    reservation.write(
        repo,
        worktree_git(repo)?
            .args(["restore", "--source", new, "--staged", "--"])
            .args(paths),
        paths,
    )?;
    Ok(())
}
