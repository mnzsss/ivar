#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::os::unix::fs::symlink;

use camino::{Utf8Path, Utf8PathBuf};

use super::*;
use crate::test_support::{canonical_temp_dir, git as sh, seeded_repo, write_executable};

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
fn a_file_that_became_a_folder_of_only_an_env_file_is_committed_as_removed() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    write(&repo, "a", "file\n");
    write(&repo, "b.txt", "one\n");
    save(&repo, "start");

    remove(&repo.join("a"));
    write(&repo, "a/.env", "SECRET=1\n");
    write(&repo, "b.txt", "two\n");

    let outcome = commit_paths(&repo, &paths(&["a", "b.txt"]), "others").unwrap();
    assert_eq!(outcome, CommitOutcome::Committed);

    assert_eq!(out(&repo, &["show", "HEAD:b.txt"]), "two");
    assert_eq!(tree(&repo), ["README.md", "b.txt"]);
    // Nothing ignores this `.env`, so git goes on listing it as new.
    assert_eq!(out(&repo, &["status", "--porcelain", "--", "a"]), "?? a/");
    assert!(repo.join("a/.env").exists());
    assert_eq!(commits_with(&repo, "SECRET=1"), "");
}

#[test]
fn a_file_that_became_a_folder_of_only_ignored_files_is_committed_as_removed() {
    for staged in [false, true] {
        let (_guard, dir) = canonical_temp_dir();
        let repo = repo(&dir);
        write(&repo, ".gitignore", "segredo.txt\n");
        write(&repo, "a", "file\n");
        save(&repo, "start");
        remove(&repo.join("a"));
        write(&repo, "a/segredo.txt", "SECRET\n");
        if staged {
            sh(&repo, &["rm", "--quiet", "--cached", "a"]);
        }

        let outcome = commit_paths(&repo, &paths(&["a"]), "gone").unwrap();

        assert_eq!(outcome, CommitOutcome::Committed, "{staged}");
        assert_eq!(tree(&repo), [".gitignore", "README.md"], "{staged}");
        assert_eq!(status(&repo), "", "{staged}");
        assert!(repo.join("a/segredo.txt").exists());
        let again = commit_paths(&repo, &paths(&["a"]), "again").unwrap();
        assert_eq!(again, CommitOutcome::Nothing, "{staged}");
    }
}

#[test]
fn a_file_that_became_a_folder_with_a_listed_file_keeps_the_env_file_out() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    write(&repo, "a", "file\n");
    save(&repo, "start");
    remove(&repo.join("a"));
    write(&repo, "a/notes.md", "notes\n");
    write(&repo, "a/.env", "SECRET=1\n");

    let outcome = commit_paths(&repo, &paths(&["a"]), "a folder").unwrap();

    assert_eq!(outcome, CommitOutcome::Committed);
    assert_eq!(tree(&repo), ["README.md", "a/notes.md"]);
}

#[test]
fn a_file_only_in_the_index_that_became_a_folder_makes_no_commit() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    write(&repo, ".gitignore", "segredo.txt\n");
    save(&repo, "rules");
    write(&repo, "a", "file\n");
    sh(&repo, &["add", "a"]);
    remove(&repo.join("a"));
    write(&repo, "a/segredo.txt", "SECRET\n");
    let head = out(&repo, &["rev-parse", "HEAD"]);

    let outcome = commit_paths(&repo, &paths(&["a"]), "nothing").unwrap();

    assert_eq!(outcome, CommitOutcome::Nothing);
    assert_eq!(out(&repo, &["rev-parse", "HEAD"]), head);
    assert_eq!(status(&repo), "");
    assert!(repo.join("a/segredo.txt").exists());
}

#[test]
fn a_refused_commit_leaves_a_file_that_became_a_folder_as_it_was() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    write(&repo, "a", "file\n");
    write(&repo, "b.txt", "one\n");
    save(&repo, "start");
    remove(&repo.join("a"));
    write(&repo, "a/.env", "SECRET=1\n");
    write(&repo, "b.txt", "FORBIDDEN\n");
    write_executable(
        &repo.join(".git/hooks/pre-commit"),
        "#!/bin/sh\n! git diff --cached | grep -q '^+FORBIDDEN'\n",
    );
    sh(&repo, &["config", "core.hooksPath", ".git/hooks"]);
    let head = out(&repo, &["rev-parse", "HEAD"]);
    let before = status(&repo);

    let refused = commit_paths(&repo, &paths(&["a", "b.txt"]), "others");

    assert!(matches!(refused, Err(Error::Refused { .. })), "{refused:?}");
    assert_eq!(out(&repo, &["rev-parse", "HEAD"]), head);
    assert_eq!(status(&repo), before);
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

fn commit_docs(repo: &Utf8Path) -> CommitOutcome {
    commit_paths(repo, &paths(&["docs"]), "docs").unwrap()
}

fn status(repo: &Utf8Path) -> String {
    out(repo, &["status", "--porcelain", "--untracked-files=all"])
}

/// The commits of any branch that added or took away `text`.
fn commits_with(repo: &Utf8Path, text: &str) -> String {
    out(repo, &["log", "--all", "--oneline", &format!("-S{text}")])
}

#[test]
fn a_file_taken_out_of_git_is_not_put_back_while_git_ignores_it() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    write(&repo, "docs/config.json", "one\n");
    write(&repo, "docs/notes.md", "one\n");
    save(&repo, "docs");
    write(&repo, "docs/.gitignore", "config.json\n");
    sh(&repo, &["rm", "--quiet", "--cached", "docs/config.json"]);
    write(&repo, "docs/config.json", "TOKEN-123\n");
    write(&repo, "docs/notes.md", "two\n");
    write(&repo, "beside.md", "beside\n");
    sh(&repo, &["add", "beside.md"]);

    assert_eq!(commit_docs(&repo), CommitOutcome::Committed);

    assert_eq!(
        tree(&repo),
        ["README.md", "docs/.gitignore", "docs/notes.md"]
    );
    assert_eq!(out(&repo, &["show", "HEAD:docs/notes.md"]), "two");
    assert_eq!(commits_with(&repo, "TOKEN-123"), "");
    assert!(repo.join("docs/config.json").exists());
    assert_eq!(
        out(&repo, &["diff", "--cached", "--name-only"]),
        "beside.md"
    );
    assert_eq!(commit_docs(&repo), CommitOutcome::Nothing);
}

#[test]
fn a_refused_commit_leaves_no_commit_of_the_removals() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    write(&repo, "docs/config.json", "one\n");
    write(&repo, "docs/notes.md", "one\n");
    save(&repo, "docs");
    write(&repo, ".git/info/exclude", "docs/config.json\n");
    sh(&repo, &["rm", "--quiet", "--cached", "docs/config.json"]);
    write(&repo, "docs/notes.md", "FORBIDDEN\n");
    write_executable(
        &repo.join(".git/hooks/pre-commit"),
        "#!/bin/sh\n! git diff --cached | grep -q '^+FORBIDDEN'\n",
    );
    sh(&repo, &["config", "core.hooksPath", ".git/hooks"]);
    let head = out(&repo, &["rev-parse", "HEAD"]);
    let before = status(&repo);

    let refused = commit_paths(&repo, &paths(&["docs"]), "docs");

    assert!(matches!(refused, Err(Error::Refused { .. })), "{refused:?}");
    assert_eq!(out(&repo, &["rev-parse", "HEAD"]), head);
    assert_eq!(status(&repo), before);
}

#[test]
fn taking_a_file_out_of_git_is_a_commit_of_its_own_too() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    write(&repo, "docs/config.json", "one\n");
    save(&repo, "docs");
    let linked = dir.join("linked");
    sh(&repo, &["worktree", "add", "-b", "other", linked.as_str()]);
    assert!(linked.join(".git").is_file());
    write(&repo, ".git/info/exclude", "docs/config.json\n");
    sh(&linked, &["rm", "--quiet", "--cached", "docs/config.json"]);

    assert_eq!(commit_docs(&linked), CommitOutcome::Committed);

    assert_eq!(
        out(&linked, &["show", "--name-status", "--format=%s", "HEAD"]),
        "docs\n\nD\tdocs/config.json"
    );
    assert!(linked.join("docs/config.json").exists());
    assert_eq!(status(&linked), "");
}

#[test]
fn a_file_taken_out_of_git_that_nothing_ignores_goes_on_being_committed() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    write(&repo, "docs/config.json", "one\n");
    save(&repo, "docs");
    sh(&repo, &["rm", "--quiet", "--cached", "docs/config.json"]);
    write(&repo, "docs/config.json", "two\n");

    assert_eq!(commit_docs(&repo), CommitOutcome::Committed);

    assert_eq!(out(&repo, &["show", "HEAD:docs/config.json"]), "two");
    assert_eq!(status(&repo), "");
}

#[test]
fn a_file_that_was_staged_is_committed_though_git_ignores_it() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    write(&repo, "docs/.gitignore", "*.log\n");
    save(&repo, "rules");
    write(&repo, "docs/staged.log", "one\n");
    sh(&repo, &["add", "-f", "docs/staged.log"]);
    write(&repo, "docs/staged.log", "two\n");
    write(&repo, "docs/intended.log", "one\n");
    sh(
        &repo,
        &["add", "-f", "--intent-to-add", "docs/intended.log"],
    );
    write(&repo, "docs/ignored.log", "one\n");

    assert_eq!(commit_docs(&repo), CommitOutcome::Committed);

    assert_eq!(
        tree(&repo),
        ["README.md", "docs/.gitignore", "docs/staged.log"]
    );
    assert_eq!(out(&repo, &["show", "HEAD:docs/staged.log"]), "two");
    assert_eq!(status(&repo), "");
    assert_eq!(commit_docs(&repo), CommitOutcome::Nothing);
}

#[test]
fn what_is_only_staged_does_not_stop_a_commit() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    write(&repo, "docs/undone.md", "one\n");
    write(&repo, "docs/taken.md", "one\n");
    save(&repo, "docs");
    write(&repo, "docs/undone.md", "two\n");
    sh(&repo, &["add", "docs/undone.md"]);
    write(&repo, "docs/undone.md", "one\n");
    sh(&repo, &["rm", "--quiet", "--cached", "docs/taken.md"]);
    write(&repo, "docs/staged.md", "new\n");
    sh(&repo, &["add", "docs/staged.md"]);
    remove(&repo.join("docs/staged.md"));
    write(&repo, "docs/intended.md", "new\n");
    sh(&repo, &["add", "--intent-to-add", "docs/intended.md"]);
    remove(&repo.join("docs/intended.md"));

    assert_eq!(commit_docs(&repo), CommitOutcome::Nothing);

    assert_eq!(status(&repo), "");
    write(&repo, "docs/undone.md", "three\n");
    assert_eq!(commit_docs(&repo), CommitOutcome::Committed);
    assert_eq!(out(&repo, &["show", "HEAD:docs/undone.md"]), "three");
}

#[test]
fn what_is_only_staged_does_not_stop_the_first_commit() {
    let (_guard, repo) = canonical_temp_dir();
    sh(&repo, &["init", "--quiet", "--initial-branch", "main", "."]);
    sh(&repo, &["config", "user.name", "ivar tests"]);
    sh(&repo, &["config", "user.email", "tests@ivar.invalid"]);
    sh(&repo, &["config", "commit.gpgsign", "false"]);
    write(&repo, "docs/staged.md", "new\n");
    sh(&repo, &["add", "docs/staged.md"]);
    remove(&repo.join("docs/staged.md"));
    write(&repo, "docs/intended.md", "new\n");
    sh(&repo, &["add", "--intent-to-add", "docs/intended.md"]);
    remove(&repo.join("docs/intended.md"));

    assert_eq!(commit_docs(&repo), CommitOutcome::Nothing);

    assert_eq!(status(&repo), "");
    write(&repo, "docs/notes.md", "one\n");
    assert_eq!(commit_docs(&repo), CommitOutcome::Committed);
    assert_eq!(tree(&repo), ["docs/notes.md"]);
}

#[test]
fn a_rename_that_only_changes_the_case_is_committed() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    write(&repo, "docs/Notes.md", "one\n");
    save(&repo, "docs");
    sh(&repo, &["mv", "docs/Notes.md", "docs/notes.md"]);
    // A disk that takes the two names for one needs the old one gone first.
    let one_name = repo.join("docs/Notes.md").exists();

    assert_eq!(commit_docs(&repo), CommitOutcome::Committed);

    assert_eq!(tree(&repo), ["README.md", "docs/notes.md"]);
    assert_eq!(status(&repo), "");
    let commits = out(&repo, &["rev-list", "--count", "HEAD"]);
    assert_eq!(commits, if one_name { "4" } else { "3" });
}

#[test]
fn an_env_file_is_only_ever_taken_out() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    for taken_out in [false, true] {
        write(&repo, "docs/.env", "KEY=1\n");
        save(&repo, "by hand");
        write(&repo, "docs/.env", "KEY=MINE\n");
        assert_eq!(commit_docs(&repo), CommitOutcome::Nothing, "{taken_out}");

        if taken_out {
            sh(&repo, &["rm", "--quiet", "--cached", "docs/.env"]);
        } else {
            remove(&repo.join("docs/.env"));
        }
        assert_eq!(commit_docs(&repo), CommitOutcome::Committed, "{taken_out}");

        assert_eq!(tree(&repo), ["README.md"], "{taken_out}");
        assert_eq!(commits_with(&repo, "KEY=MINE"), "", "{taken_out}");
        assert_eq!(repo.join("docs/.env").exists(), taken_out);
    }
}

#[test]
fn a_file_git_has_under_another_way_to_write_its_name_is_not_new() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    sh(&repo, &["config", "core.precomposeunicode", "false"]);
    sh(&repo, &["config", "core.quotepath", "false"]);
    write(&repo, "docs/caf\u{e9}.md", "one\n");
    save(&repo, "docs");
    let other = repo.join("docs/cafe\u{301}.md");
    // What a disk does where the two are one name.
    if !other.exists() {
        std::fs::hard_link(repo.join("docs/caf\u{e9}.md"), other).unwrap();
    }
    write(&repo, "docs/ni\u{f1}o.md", "new\n");

    let changed = crate::git::exec::changed_paths(&repo).unwrap();
    assert_eq!(changed, paths(&["docs/ni\u{f1}o.md"]));
    assert_eq!(commit_docs(&repo), CommitOutcome::Committed);

    assert_eq!(
        out(&repo, &["show", "--name-only", "--format=", "HEAD"]),
        "docs/ni\u{f1}o.md"
    );
}

#[test]
fn a_hard_link_under_another_name_is_new() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = repo(&dir);
    write(&repo, "docs/caf\u{e9}.md", "one\n");
    save(&repo, "docs");
    let other = "docs/r\u{e9}sum\u{e9}.md";
    std::fs::hard_link(repo.join("docs/caf\u{e9}.md"), repo.join(other)).unwrap();

    let changed = crate::git::exec::changed_paths(&repo).unwrap();
    assert_eq!(changed, paths(&[other]));
    assert_eq!(commit_docs(&repo), CommitOutcome::Committed);

    assert_eq!(status(&repo), "");
}
