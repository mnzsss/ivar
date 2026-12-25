#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::os::unix::fs::symlink;

use camino::{Utf8Path, Utf8PathBuf};

use super::*;
use crate::test_support::{canonical_temp_dir, git as sh, seeded_repo};

const OUTSIDE: &str = "text that lives outside the repository";

fn repo(dir: &Utf8Path) -> Utf8PathBuf {
    let repo = seeded_repo(&dir.join("repo"), "main");
    sh(&repo, &["config", "user.name", "ivar tests"]);
    sh(&repo, &["config", "user.email", "tests@ivar.invalid"]);
    sh(&repo, &["config", "commit.gpgsign", "false"]);
    repo
}

fn write(dir: &Utf8Path, rel: &str, text: &str) {
    let path = dir.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn out(cwd: &Utf8Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn save(repo: &Utf8Path, message: &str) {
    sh(repo, &["add", "-A"]);
    sh(repo, &["commit", "-m", message]);
}

fn paths(list: &[&str]) -> Vec<Utf8PathBuf> {
    list.iter().map(Utf8PathBuf::from).collect()
}

fn remove(path: &Utf8Path) {
    let meta = std::fs::symlink_metadata(path).unwrap();
    if meta.is_dir() {
        std::fs::remove_dir_all(path).unwrap();
    } else {
        std::fs::remove_file(path).unwrap();
    }
}

fn tree(repo: &Utf8Path) -> Vec<String> {
    out(repo, &["ls-tree", "-r", "--name-only", "HEAD"])
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_link_or_a_file_that_became_a_folder_is_committed() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    symlink("nowhere", repo.join("top_link")).unwrap();
    write(&repo, "top_file", "file\n");
    std::fs::create_dir_all(repo.join("sub")).unwrap();
    symlink("nowhere", repo.join("sub/inner_link")).unwrap();
    write(&repo, "sub/inner_file", "file\n");
    save(&repo, "links and files");

    for name in ["top_link", "top_file", "sub/inner_link", "sub/inner_file"] {
        remove(&repo.join(name));
        write(&repo, &format!("{name}/a.txt"), "inside\n");
    }

    let asked = paths(&["top_link", "top_file", "sub"]);
    let outcome = commit_paths(&repo, &asked, "kinds").unwrap();
    assert!(matches!(outcome, CommitOutcome::Committed));

    assert_eq!(
        tree(&repo),
        [
            "README.md",
            "sub/inner_file/a.txt",
            "sub/inner_link/a.txt",
            "top_file/a.txt",
            "top_link/a.txt",
        ]
    );
    let status = out(
        &repo,
        &["status", "--porcelain", "--", "top_link", "top_file", "sub"],
    );
    assert_eq!(status, "");
}

#[test]
fn a_folder_that_became_a_link_is_committed_as_the_link() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    for name in ["same", "other", "gone", "sub/same"] {
        write(&repo, &format!("{name}/f.txt"), "inside\n");
    }
    write(&repo, "twin/f.txt", "inside\n");
    write(&dir, "outside/f.txt", OUTSIDE);
    save(&repo, "folders");

    remove(&repo.join("same"));
    symlink("twin", repo.join("same")).unwrap();
    remove(&repo.join("other"));
    symlink("../outside", repo.join("other")).unwrap();
    remove(&repo.join("gone"));
    symlink("nowhere", repo.join("gone")).unwrap();
    remove(&repo.join("sub/same"));
    symlink("../twin", repo.join("sub/same")).unwrap();

    let asked = paths(&["same", "other", "gone", "sub"]);
    let outcome = commit_paths(&repo, &asked, "links").unwrap();
    assert!(matches!(outcome, CommitOutcome::Committed));

    for name in ["same", "other", "gone", "sub/same"] {
        let entry = out(&repo, &["ls-tree", "HEAD", name]);
        assert!(entry.starts_with("120000 "), "{name}: {entry}");
    }
    let objects = out(&repo, &["cat-file", "--batch-all-objects", "--batch"]);
    assert!(!objects.contains(OUTSIDE));
    let status = out(
        &repo,
        &[
            "status",
            "--porcelain",
            "--",
            "same",
            "other",
            "gone",
            "sub",
        ],
    );
    assert_eq!(status, "");
}

#[test]
fn a_path_that_changed_kind_does_not_stop_the_others() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    symlink("nowhere", repo.join("skills_a")).unwrap();
    write(&repo, "skills_b/SKILL.md", "one\n");
    save(&repo, "skills");

    remove(&repo.join("skills_a"));
    write(&repo, "skills_a/SKILL.md", "new\n");
    write(&repo, "skills_b/SKILL.md", "two\n");
    write(&repo, "README.md", "staged\n");
    sh(&repo, &["add", "README.md"]);

    let asked = paths(&["skills_a", "skills_b"]);
    let outcome = commit_paths(&repo, &asked, "skills").unwrap();
    assert!(matches!(outcome, CommitOutcome::Committed));

    let committed = out(&repo, &["show", "--name-only", "--format=", "HEAD"]);
    assert_eq!(committed, "skills_a\nskills_a/SKILL.md\nskills_b/SKILL.md");
    assert_eq!(
        out(&repo, &["diff", "--cached", "--name-only"]),
        "README.md"
    );
}

#[test]
fn a_folder_that_only_holds_an_env_file_is_left_for_later() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    write(&repo, "a", "file\n");
    write(&repo, "b.txt", "one\n");
    save(&repo, "start");

    remove(&repo.join("a"));
    write(&repo, "a/.env", "SECRET=1\n");
    write(&repo, "b.txt", "two\n");

    let outcome = commit_paths(&repo, &paths(&["a", "b.txt"]), "others").unwrap();
    assert!(matches!(outcome, CommitOutcome::Committed));

    assert_eq!(out(&repo, &["show", "HEAD:b.txt"]), "two");
    assert_eq!(tree(&repo), ["README.md", "a", "b.txt"]);
    assert!(!out(&repo, &["status", "--porcelain", "--", "a"]).is_empty());
}

#[test]
fn a_submodule_that_moved_is_still_committed() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    let inner = repo.join("vendor");
    std::fs::create_dir_all(&inner).unwrap();
    sh(&inner, &["init", "--initial-branch", "main", "."]);
    write(&inner, "f.txt", "one\n");
    sh(&inner, &["add", "f.txt"]);
    sh(&inner, &["commit", "-m", "one"]);
    save(&repo, "with vendor");

    write(&inner, "f.txt", "two\n");
    sh(&inner, &["commit", "-am", "two"]);
    let moved = out(&inner, &["rev-parse", "HEAD"]);

    let outcome = commit_paths(&repo, &paths(&["vendor"]), "bump").unwrap();
    assert!(matches!(outcome, CommitOutcome::Committed));

    assert_eq!(
        out(&repo, &["ls-tree", "HEAD", "vendor"]),
        format!("160000 commit {moved}\tvendor")
    );
}

#[test]
fn a_folder_that_became_a_file_is_committed_as_the_file() {
    for staged in [false, true] {
        let (_guard, dir) = canonical_temp_dir();
        let repo = repo(&dir);
        write(&repo, "skills/notes/SKILL.md", "one\n");
        write(&repo, "skills/notes/rules.md", "two\n");
        save(&repo, "a folder");
        remove(&repo.join("skills/notes"));
        write(&repo, "skills/notes", "a file\n");
        if staged {
            sh(&repo, &["add", "-A"]);
        }
        let named = paths(&["skills/notes", "skills/notes/SKILL.md"]);

        let first = commit_paths(&repo, &named, "a file").unwrap();

        assert_eq!(first, CommitOutcome::Committed, "{staged}");
        assert!(tree(&repo).contains(&"skills/notes".to_owned()));
        assert!(
            !tree(&repo)
                .iter()
                .any(|path| path.starts_with("skills/notes/"))
        );
        let second = commit_paths(&repo, &named, "again").unwrap();
        assert_eq!(second, CommitOutcome::Nothing, "{staged}");
    }
}

#[test]
fn a_commit_takes_more_paths_than_a_command_line_holds() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    let top = "a".repeat(240);
    let folder = format!("{top}/{}/{}", "b".repeat(240), "c".repeat(240));
    let names: Vec<String> = (0..3000)
        .map(|index| format!("{folder}/{index:04}.md"))
        .collect();
    assert!(names.iter().map(String::len).sum::<usize>() > 2 * 1024 * 1024);
    for name in &names {
        write(&repo, name, "x\n");
    }

    let outcome = commit_paths(&repo, &paths(&[&top]), "many").unwrap();

    assert!(matches!(outcome, CommitOutcome::Committed));
    assert_eq!(tree(&repo).len(), names.len() + 1);
    assert_eq!(out(&repo, &["status", "--porcelain"]), "");
}
