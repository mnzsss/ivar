//! Reviewed, local-only writes to the editable clone.

use std::io::Write;
use std::process::{Command, Stdio};

use camino::Utf8Path;

use super::{Edits, Preview, blocked};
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
    let flags = run_git(
        git(repo).args(["ls-files", "-v", "-z", "--", "profile/"]),
        None,
        "inspect Git index flags",
    )?;
    let hidden = flags
        .split('\0')
        .filter_map(|entry| entry.bytes().next())
        .any(|flag| flag.is_ascii_lowercase() || flag == b'S');
    if !staged.is_empty() || !profile.is_empty() || hidden {
        return Err(blocked(
            "profile.dirty",
            "profile import requires a clean index and clean profile paths",
        ));
    }
    Ok(branch)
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
    let error = || Failure::blocked("profile.git", format!("could not {operation}"));
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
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
        .map(|value| value.trim().to_owned())
        .map_err(|_| error())
}

pub(super) fn commit(repo: &Utf8Path, preview: &Preview, edits: &Edits) -> Result<String, Failure> {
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
    checkout(repo, &preview.head, &oid)?;
    if let Err(error) = run_git(
        git(repo).args(["update-ref", &branch, &oid, &preview.head]),
        None,
        "advance the profile branch",
    ) {
        checkout(repo, &oid, &preview.head)?;
        return Err(error);
    }
    Ok(oid)
}

fn checkout(repo: &Utf8Path, from: &str, to: &str) -> Result<(), Failure> {
    run_git(
        worktree_git(repo)?.args(["read-tree", "-m", "-u", from, to]),
        None,
        "update the editable profile paths",
    )?;
    Ok(())
}
