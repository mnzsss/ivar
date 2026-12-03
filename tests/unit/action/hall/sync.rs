#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

//! `sync_hall` against real git: a hall with a bare remote and, when a test
//! needs another machine, a second clone.

use std::cell::Cell;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};
use tempfile::TempDir;

use super::*;
use crate::action::agent::run::HostDeps;
use crate::action::hall::{InitInput, init};
use crate::error::Failure;
use crate::git::{Git, System};
use crate::test_support::hall_root;

/// A hall on `main` with a pushed first commit, and the bare remote it tracks.
struct Fixture {
    _guard: TempDir,
    root: Utf8PathBuf,
    remote: Utf8PathBuf,
    layout: Layout,
}

/// Built once per process and copied into each test.
fn fixture() -> Fixture {
    let (guard, root) = crate::test_support::copied_hall("hall-sync", built);
    let remote = root.parent().unwrap().join("remote.git");
    let layout = Layout::at(root.clone());
    Fixture {
        _guard: guard,
        root,
        remote,
        layout,
    }
}

fn built() -> (TempDir, Utf8PathBuf) {
    let (guard, root) = hall_root();
    let remote = root.parent().unwrap().join("remote.git");
    run(
        root.parent().unwrap(),
        &[
            "init",
            "--bare",
            "--initial-branch",
            "main",
            remote.as_str(),
        ],
    );

    let ctx = Ctx::new(root.clone());
    init(
        &ctx,
        &InitInput {
            path: Utf8PathBuf::from("."),
            name: None,
            provider: None,
            git: true,
            origin: None,
        },
    )
    .unwrap();
    configure(&root);
    let ignore = root.join(".gitignore");
    let mut lines = std::fs::read_to_string(&ignore).unwrap();
    lines.push_str(".env\n");
    std::fs::write(&ignore, lines).unwrap();
    run(&root, &["add", "-A"]);
    run(&root, &["commit", "-m", "first"]);
    run(&root, &["remote", "add", "origin", remote.as_str()]);
    run(&root, &["push", "-u", "origin", "main"]);
    (guard, root)
}

fn configure(dir: &Utf8Path) {
    run(dir, &["config", "user.name", "ivar tests"]);
    run(dir, &["config", "user.email", "tests@ivar.invalid"]);
    run(dir, &["config", "commit.gpgsign", "false"]);
    run(dir, &["config", "core.hooksPath", ".git/hooks"]);
}

/// git in `cwd`, returning its stdout and panicking on failure.
fn run(cwd: &Utf8Path, args: &[&str]) -> String {
    let (ok, stdout, stderr) = run_raw(cwd, args);
    assert!(ok, "git {} failed in {cwd}: {stderr}", args.join(" "));
    stdout
}

fn run_raw(cwd: &Utf8Path, args: &[&str]) -> (bool, String, String) {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .unwrap();
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned(),
        String::from_utf8_lossy(&output.stderr)
            .trim_end()
            .to_owned(),
    )
}

fn write(root: &Utf8Path, relative: &str, content: &str) {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn read(root: &Utf8Path, relative: &str) -> String {
    std::fs::read_to_string(root.join(relative)).unwrap()
}

/// Commit subjects on `branch` in `dir`, newest first.
fn subjects(dir: &Utf8Path, rev: &str) -> Vec<String> {
    run(dir, &["log", "--format=%s", rev])
        .lines()
        .map(str::to_owned)
        .collect()
}

/// The paths a commit touched.
fn touched(dir: &Utf8Path, rev: &str) -> Vec<String> {
    let mut paths: Vec<String> = run(dir, &["show", "--format=", "--name-only", rev])
        .lines()
        .map(str::to_owned)
        .collect();
    paths.sort();
    paths
}

/// A second clone of the remote: another machine.
fn other_machine(fixture: &Fixture) -> Utf8PathBuf {
    let dir = fixture.root.parent().unwrap().join("other");
    run(
        fixture.root.parent().unwrap(),
        &["clone", fixture.remote.as_str(), dir.as_str()],
    );
    configure(&dir);
    dir
}

/// The other machine commits and pushes `content` to `relative`.
fn push_from_other(fixture: &Fixture, relative: &str, content: &str) {
    let other = other_machine(fixture);
    write(&other, relative, content);
    run(&other, &["add", "-A"]);
    run(&other, &["commit", "-m", "other machine"]);
    run(&other, &["push", "origin", "main"]);
}

/// What a test's host answers when the conflict-resolving agent must not run.
fn no_agent_host() -> Result<HostDeps, Failure> {
    Err(Failure::failed(
        "test.no_agent",
        "no agent runs in this test",
    ))
}

fn sync_manual(fixture: &Fixture) -> HallSync {
    sync_hall_with(
        &fixture.layout,
        &System,
        &SyncRequest::manual(),
        &resolver::Env {
            host: &no_agent_host,
            timeout: Duration::from_secs(5),
        },
    )
}

fn codes(sync: &HallSync) -> Vec<&'static str> {
    sync.warnings.iter().map(|warning| warning.code).collect()
}

fn operation<'a>(paths: &'a [Utf8PathBuf], message: &'a str) -> SyncRequest<'a> {
    SyncRequest {
        trigger: Trigger::Manual,
        operation: Some(OperationCommit { paths, message }),
    }
}

fn install_hook(root: &Utf8Path, script: &str) {
    let hook = root.join(".git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn set_manifest_flag(layout: &Layout, key: &str, value: bool) {
    let path = layout.root().join("ivar.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest[key] = serde_json::json!(value);
    std::fs::write(path, serde_json::to_string_pretty(&manifest).unwrap()).unwrap();
}

// -- the general commit ----------------------------------------------------

#[test]
fn everything_pending_is_committed_and_pushed_except_what_is_ignored() {
    let f = fixture();
    write(&f.root, "docs/memory/page.md", "new page\n");
    write(&f.root, "ivar.json.bak", "modified later\n");
    write(&f.root, ".env", "SECRET=1\n");
    write(&f.root, ".ivar/state.json", "{}\n");
    write(&f.root, ".ivar/skills/state.json", "{}\n");
    write(&f.root, "kept.md", "to be deleted\n");
    run(&f.root, &["add", "kept.md"]);
    run(&f.root, &["commit", "-m", "kept"]);
    run(&f.root, &["push", "origin", "main"]);
    std::fs::remove_file(f.root.join("kept.md")).unwrap();
    write(&f.root, "HALL.md", "edited\n");
    write(&f.root, "staged.md", "staged\n");
    run(&f.root, &["add", "staged.md"]);

    let sync = sync_manual(&f);

    assert!(sync.general_committed && sync.pushed, "{sync:?}");
    assert!(!sync.operation_committed);
    assert!(sync.warnings.is_empty(), "{:?}", sync.warnings);
    let subjects = subjects(&f.root, "HEAD");
    assert_eq!(subjects[0], GENERAL_MESSAGE);
    assert_eq!(
        touched(&f.root, "HEAD"),
        [
            ".ivar/skills/state.json",
            "HALL.md",
            "docs/memory/page.md",
            "ivar.json.bak",
            "kept.md",
            "staged.md",
        ]
    );
    assert!(run(&f.root, &["status", "--porcelain"]).is_empty());
    assert_eq!(
        run(&f.remote, &["rev-parse", "main"]),
        run(&f.root, &["rev-parse", "HEAD"])
    );
}

#[test]
fn a_dotenv_is_never_committed_even_when_gitignore_forgot_it() {
    let f = fixture();
    std::fs::write(f.root.join(".gitignore"), ".ivar/*\n").unwrap();
    run(&f.root, &["add", "-A"]);
    run(&f.root, &["commit", "-m", "drop the .env line"]);
    write(&f.root, ".env", "SECRET=1\n");
    write(&f.root, "sub/.env", "SECRET=2\n");
    write(&f.root, "page.md", "x\n");

    let sync = sync_manual(&f);

    assert!(sync.general_committed);
    assert_eq!(touched(&f.root, "HEAD"), ["page.md"]);
    let tracked = run(&f.root, &["ls-files"]);
    assert!(!tracked.contains(".env"), "{tracked}");
}

#[test]
fn nothing_pending_means_no_commit_no_push_and_no_warning() {
    let f = fixture();
    let before = run(&f.root, &["rev-parse", "HEAD"]);

    let sync = sync_manual(&f);

    assert!(!sync.general_committed && !sync.operation_committed && !sync.pushed);
    assert!(sync.warnings.is_empty(), "{:?}", sync.warnings);
    assert_eq!(run(&f.root, &["rev-parse", "HEAD"]), before);
}

#[test]
fn a_tree_that_only_differs_by_ignored_files_is_nothing_pending() {
    let f = fixture();
    write(&f.root, ".env", "x\n");
    write(&f.root, ".ivar/graph.db", "x\n");

    let sync = sync_manual(&f);

    assert!(!sync.general_committed, "{sync:?}");
    assert!(sync.warnings.is_empty());
}

// -- the operation's commit --------------------------------------------------

#[test]
fn the_operation_commit_holds_only_its_paths_and_the_general_commit_the_rest() {
    let f = fixture();
    write(&f.root, "docs/memory/a.md", "a\n");
    write(&f.root, "docs/memory/b.md", "b\n");
    write(&f.root, "other.md", "other\n");
    write(&f.root, "staged.md", "staged by the user\n");
    run(&f.root, &["add", "staged.md"]);
    let paths = vec![
        Utf8PathBuf::from("docs/memory/a.md"),
        Utf8PathBuf::from("docs/memory/b.md"),
    ];

    let sync = sync_hall(
        &f.layout,
        &System,
        &operation(&paths, "feat(memory): Add two pages"),
    );

    assert!(sync.operation_committed && sync.general_committed && sync.pushed);
    assert!(sync.warnings.is_empty(), "{:?}", sync.warnings);
    assert_eq!(
        subjects(&f.root, "HEAD")[..2],
        [GENERAL_MESSAGE, "feat(memory): Add two pages"]
    );
    assert_eq!(
        touched(&f.root, "HEAD~1"),
        ["docs/memory/a.md", "docs/memory/b.md"]
    );
    // The user's staged file is the general commit's, not the operation's.
    assert_eq!(touched(&f.root, "HEAD"), ["other.md", "staged.md"]);
}

#[test]
fn the_operation_commit_leaves_what_the_user_staged_for_other_paths_staged() {
    let f = fixture();
    write(&f.root, "op.md", "op\n");
    write(&f.root, "staged.md", "staged\n");
    run(&f.root, &["add", "staged.md"]);
    // Refuse the general commit so that what is left can be looked at.
    install_hook(
        &f.root,
        "git diff --cached --name-only | grep -q '^staged' && echo refused >&2 && exit 1; exit 0",
    );
    let paths = vec![Utf8PathBuf::from("op.md")];

    let sync = sync_hall(&f.layout, &System, &operation(&paths, "chore: op"));

    assert!(sync.operation_committed);
    assert!(!sync.general_committed);
    assert_eq!(touched(&f.root, "HEAD"), ["op.md"]);
    assert_eq!(
        run(&f.root, &["diff", "--cached", "--name-only"]),
        "staged.md"
    );
}

#[test]
fn an_operation_deleting_a_tracked_file_commits_the_deletion() {
    let f = fixture();
    write(&f.root, "gone.md", "x\n");
    run(&f.root, &["add", "gone.md"]);
    run(&f.root, &["commit", "-m", "add gone"]);
    run(&f.root, &["push", "origin", "main"]);
    std::fs::remove_file(f.root.join("gone.md")).unwrap();
    let paths = vec![Utf8PathBuf::from("gone.md")];

    let sync = sync_hall(&f.layout, &System, &operation(&paths, "chore: remove"));

    assert!(sync.operation_committed && !sync.general_committed);
    assert_eq!(subjects(&f.root, "HEAD")[0], "chore: remove");
    assert_eq!(touched(&f.root, "HEAD"), ["gone.md"]);
}

#[test]
fn operation_paths_that_are_ignored_outside_the_hall_or_unknown_never_enter_a_commit() {
    let f = fixture();
    write(&f.root, ".env", "SECRET=1\n");
    write(&f.root, ".ivar/state.json", "{}\n");
    let outside = f.root.parent().unwrap().join("outside.md");
    std::fs::write(&outside, "outside\n").unwrap();
    let paths = vec![
        Utf8PathBuf::from(".env"),
        Utf8PathBuf::from(".ivar/state.json"),
        Utf8PathBuf::from("never-existed.md"),
        Utf8PathBuf::from("../outside.md"),
        outside,
        f.root.join(".env"),
    ];
    let before = run(&f.root, &["rev-parse", "HEAD"]);

    let sync = sync_hall(&f.layout, &System, &operation(&paths, "chore: nothing"));

    assert!(
        !sync.operation_committed && !sync.general_committed,
        "{sync:?}"
    );
    assert!(sync.warnings.is_empty(), "{:?}", sync.warnings);
    assert_eq!(run(&f.root, &["rev-parse", "HEAD"]), before);
}

#[test]
fn an_absolute_path_inside_the_hall_is_taken_as_relative() {
    let f = fixture();
    write(&f.root, "docs/a.md", "a\n");
    let paths = vec![f.root.join("docs/a.md")];

    let sync = sync_hall(&f.layout, &System, &operation(&paths, "docs: a"));

    assert!(sync.operation_committed);
    assert_eq!(touched(&f.root, "HEAD"), ["docs/a.md"]);
}

#[test]
fn an_operation_without_paths_makes_no_operation_commit() {
    let f = fixture();
    write(&f.root, "x.md", "x\n");

    let sync = sync_hall(&f.layout, &System, &operation(&[], "chore: nothing"));

    assert!(!sync.operation_committed && sync.general_committed);
}

// -- hooks ------------------------------------------------------------------

#[test]
fn a_refused_operation_commit_skips_the_general_one_and_still_pushes_what_exists() {
    let f = fixture();
    // An earlier, failed attempt left a commit behind.
    write(&f.root, "earlier.md", "e\n");
    run(&f.root, &["add", "-A"]);
    run(&f.root, &["commit", "-m", "earlier"]);
    write(&f.root, "op.md", "op\n");
    write(&f.root, "rest.md", "rest\n");
    install_hook(&f.root, "echo 'hook: file too large' >&2; exit 1");
    let paths = vec![Utf8PathBuf::from("op.md")];

    let sync = sync_hall(&f.layout, &System, &operation(&paths, "chore: op"));

    assert_eq!(codes(&sync), ["hall.commit_failed"]);
    assert!(
        sync.warnings[0].what.contains("hook: file too large"),
        "{}",
        sync.warnings[0].what
    );
    assert!(!sync.operation_committed && !sync.general_committed);
    assert!(sync.pushed, "the existing commit goes up");
    assert_eq!(subjects(&f.root, "HEAD")[0], "earlier");
    // A refusal leaves the new file as it was: untracked, not half-staged.
    assert!(run(&f.root, &["status", "--porcelain"]).contains("?? op.md"));
    assert_eq!(run(&f.root, &["diff", "--cached", "--name-only"]), "");
}

#[test]
fn a_refused_general_commit_still_lets_the_operation_commit_and_the_push_through() {
    let f = fixture();
    write(&f.root, "op.md", "op\n");
    write(&f.root, "big.md", "big\n");
    install_hook(
        &f.root,
        "git diff --cached --name-only | grep -q '^big' && echo 'big.md is over 5000 tokens' >&2 && exit 1; exit 0",
    );
    let paths = vec![Utf8PathBuf::from("op.md")];

    let sync = sync_hall(&f.layout, &System, &operation(&paths, "chore: op"));

    assert_eq!(codes(&sync), ["hall.commit_failed"]);
    assert!(sync.warnings[0].what.contains("over 5000 tokens"));
    assert!(sync.operation_committed && !sync.general_committed && sync.pushed);
    assert_eq!(touched(&f.root, "HEAD"), ["op.md"]);
    assert_eq!(
        run(&f.remote, &["rev-parse", "main"]),
        run(&f.root, &["rev-parse", "HEAD"])
    );
}

#[path = "sync_push.rs"]
mod push;

#[path = "sync_agent.rs"]
mod agent;

#[path = "sync_state.rs"]
mod state;
