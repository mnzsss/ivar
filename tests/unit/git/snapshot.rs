#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::{Utf8Path, Utf8PathBuf};

use super::*;
use crate::git::System;
use crate::test_support::{git as sh, seeded_repo, utf8_temp_dir};

/// A subset of the portable set: `execution` is deliberately absent on disk.
const PORTABLE: &[&str] = &["feature.json", "plan.md", "tasks", "execution"];
const REF: &str = "refs/ivar/features/checkout";

struct Fixture {
    _guard: tempfile::TempDir,
    dir: Utf8PathBuf,
    hall: Utf8PathBuf,
    source: Utf8PathBuf,
    remote: Utf8PathBuf,
}

/// Hall A with an empty bare `origin`, and a feature dir holding portable
/// files plus two local-only files that must never travel.
fn fixture() -> Fixture {
    let (guard, dir) = utf8_temp_dir();
    let remote = dir.join("remote.git");
    sh(
        &dir,
        &[
            "init",
            "--bare",
            "--initial-branch",
            "main",
            remote.as_str(),
        ],
    );
    let hall = hall_on(&dir, "hall-a", &remote);
    let source = hall.join(".ivar/features/checkout");
    write(&source, "feature.json", "{}\n");
    write(&source, "plan.md", "# Plan\n");
    write(&source, "tasks/01-a.md", "task\n");
    write(&source, "sessions/x/state.json", "local\n");
    write(&source, "remote.json", "local\n");
    Fixture {
        _guard: guard,
        dir,
        hall,
        source,
        remote,
    }
}

fn hall_on(dir: &Utf8Path, name: &str, remote: &Utf8Path) -> Utf8PathBuf {
    let hall = seeded_repo(&dir.join(name), "main");
    sh(&hall, &["config", "user.name", "ivar tests"]);
    sh(&hall, &["config", "user.email", "tests@ivar.invalid"]);
    sh(&hall, &["config", "commit.gpgsign", "false"]);
    sh(&hall, &["remote", "add", "origin", remote.as_str()]);
    hall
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
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn snapshot(f: &Fixture, parent: Option<&str>) -> String {
    System
        .snapshot_commit(
            &f.hall,
            &f.source,
            PORTABLE,
            parent,
            "ivar: snapshot checkout",
        )
        .unwrap()
}

#[test]
fn snapshot_commit_holds_only_the_named_paths_and_leaves_the_hall_alone() {
    let f = fixture();
    let head = out(&f.hall, &["rev-parse", "HEAD"]);
    let index = std::fs::read(f.hall.join(".git/index")).unwrap();

    let sha = snapshot(&f, None);

    assert_eq!(
        out(&f.hall, &["ls-tree", "-r", "--name-only", &sha]),
        "feature.json\nplan.md\ntasks/01-a.md",
        "sessions/ and remote.json must never enter the snapshot"
    );
    assert_eq!(out(&f.hall, &["rev-parse", "HEAD"]), head);
    assert_eq!(std::fs::read(f.hall.join(".git/index")).unwrap(), index);
    assert_eq!(
        out(&f.hall, &["status", "--porcelain", "--untracked-files=no"]),
        ""
    );
}

#[test]
fn snapshot_commit_returns_the_parent_when_nothing_changed_and_chains_a_change() {
    let f = fixture();
    let first = snapshot(&f, None);

    assert_eq!(snapshot(&f, Some(&first)), first);
    assert!(
        System
            .snapshot_tree_matches(&f.hall, &f.source, PORTABLE, &first)
            .unwrap()
    );

    write(&f.source, "plan.md", "# Plan, edited\n");
    assert!(
        !System
            .snapshot_tree_matches(&f.hall, &f.source, PORTABLE, &first)
            .unwrap()
    );
    let next = snapshot(&f, Some(&first));

    assert_ne!(next, first);
    assert_eq!(out(&f.hall, &["rev-parse", &format!("{next}^")]), first);
    assert!(
        System
            .snapshot_tree_matches(&f.hall, &f.source, PORTABLE, &next)
            .unwrap()
    );
}

#[test]
fn push_ref_with_lease_creates_the_ref_and_refuses_when_the_remote_moved() {
    let f = fixture();
    let first = snapshot(&f, None);

    System
        .push_ref_with_lease(&f.hall, "origin", &first, REF, None)
        .unwrap();
    assert_eq!(
        System
            .list_remote_refs(&f.hall, "origin", "refs/ivar/features/*")
            .unwrap(),
        vec![(REF.to_owned(), first.clone())]
    );
    assert!(
        System
            .list_remote_refs(&f.hall, "origin", "refs/heads/*")
            .unwrap()
            .is_empty(),
        "the snapshot must not touch any branch on the hall remote"
    );

    // Another machine moves the ref.
    write(&f.source, "plan.md", "# Plan from hall B\n");
    let other = snapshot(&f, Some(&first));
    sh(
        &f.hall,
        &["push", "--force", "origin", &format!("{other}:{REF}")],
    );

    let stale = System.push_ref_with_lease(&f.hall, "origin", &first, REF, Some(&first));
    assert!(matches!(stale, Err(Error::Refused { .. })), "{stale:?}");
    let create = System.push_ref_with_lease(&f.hall, "origin", &first, REF, None);
    assert!(matches!(create, Err(Error::Refused { .. })), "{create:?}");

    System
        .push_ref_with_lease(&f.hall, "origin", &first, REF, Some(&other))
        .unwrap();
    assert_eq!(
        System.list_remote_refs(&f.hall, "origin", REF).unwrap(),
        vec![(REF.to_owned(), first)]
    );
}

#[test]
fn fetch_ref_is_none_when_missing_and_restore_rebuilds_the_files_on_another_hall() {
    let f = fixture();
    let sha = snapshot(&f, None);
    System
        .push_ref_with_lease(&f.hall, "origin", &sha, REF, None)
        .unwrap();
    let hall_b = hall_on(&f.dir, "hall-b", &f.remote);

    assert_eq!(
        System
            .fetch_ref(&hall_b, "origin", "refs/ivar/features/absent")
            .unwrap(),
        None
    );
    assert_eq!(
        System.fetch_ref(&hall_b, "origin", REF).unwrap(),
        Some(sha.clone())
    );
    assert_eq!(
        out(
            &hall_b,
            &["rev-parse", "refs/ivar/remote/features/checkout"]
        ),
        sha
    );

    let index = std::fs::read(hall_b.join(".git/index")).unwrap();
    let dest = hall_b.join(".ivar/features/checkout/.pull-staging");
    System.restore_snapshot(&hall_b, &sha, &dest).unwrap();

    assert_eq!(
        std::fs::read_to_string(dest.join("plan.md")).unwrap(),
        "# Plan\n"
    );
    assert_eq!(
        std::fs::read_to_string(dest.join("tasks/01-a.md")).unwrap(),
        "task\n"
    );
    assert!(!dest.join("sessions").exists());
    assert!(!dest.join("remote.json").exists());
    assert_eq!(std::fs::read(hall_b.join(".git/index")).unwrap(), index);
}

#[test]
fn delete_remote_ref_refuses_a_stale_lease_and_removes_the_ref() {
    let f = fixture();
    let first = snapshot(&f, None);
    System
        .push_ref_with_lease(&f.hall, "origin", &first, REF, None)
        .unwrap();
    write(&f.source, "plan.md", "# Plan, edited\n");
    let other = snapshot(&f, Some(&first));

    let stale = System.delete_remote_ref(&f.hall, "origin", REF, &other);
    assert!(matches!(stale, Err(Error::Refused { .. })), "{stale:?}");

    System
        .delete_remote_ref(&f.hall, "origin", REF, &first)
        .unwrap();
    assert!(
        System
            .list_remote_refs(&f.hall, "origin", "refs/ivar/features/*")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn snapshot_commit_leaves_lock_files_out_of_the_tree() {
    let f = fixture();
    write(&f.source, "execution/run.json", "{}\n");
    write(&f.source, "execution/run.json.lock", "");

    let sha = snapshot(&f, None);

    let tree = out(&f.hall, &["ls-tree", "-r", "--name-only", &sha]);
    assert!(
        tree.lines().any(|path| path == "execution/run.json"),
        "{tree}"
    );
    assert!(!tree.lines().any(|path| path.ends_with(".lock")), "{tree}");
}

#[test]
fn portable_tree_is_the_tree_a_snapshot_would_commit() {
    let f = fixture();
    write(&f.source, "execution/run.json.lock", "");
    let tree = System.portable_tree(&f.hall, &f.source, PORTABLE).unwrap();
    let head = out(&f.hall, &["rev-parse", "HEAD"]);

    let sha = snapshot(&f, None);

    assert_eq!(
        tree,
        out(&f.hall, &["rev-parse", &format!("{sha}^{{tree}}")])
    );
    assert_eq!(out(&f.hall, &["rev-parse", "HEAD"]), head);
    write(&f.source, "plan.md", "# Plan, edited\n");
    assert_ne!(
        System.portable_tree(&f.hall, &f.source, PORTABLE).unwrap(),
        tree
    );
}

#[test]
fn commit_time_reads_the_snapshot_commit_timestamp() {
    let f = fixture();
    let sha = snapshot(&f, None);

    let time = System.commit_time(&f.hall, &sha).unwrap();

    assert_eq!(
        time.to_string(),
        out(&f.hall, &["show", "-s", "--format=%ct", &sha])
    );
}

#[test]
fn a_long_feature_name_makes_a_valid_snapshot_ref_that_round_trips() {
    let f = fixture();
    let name = format!("{}name", "long-".repeat(24));
    let refname = format!("refs/ivar/features/{name}");
    sh(&f.hall, &["check-ref-format", &refname]);
    let sha = snapshot(&f, None);

    System
        .push_ref_with_lease(&f.hall, "origin", &sha, &refname, None)
        .unwrap();

    assert_eq!(
        System.fetch_ref(&f.hall, "origin", &refname).unwrap(),
        Some(sha)
    );
}

#[test]
fn a_crlf_file_round_trips_byte_exact_when_the_hall_converts_line_endings() {
    let f = fixture();
    sh(&f.hall, &["config", "core.autocrlf", "true"]);
    let crlf = b"line one\r\nline two\r\n";
    std::fs::write(f.source.join("plan.md"), crlf).unwrap();
    let sha = snapshot(&f, None);

    let blob = std::process::Command::new("git")
        .args(["cat-file", "blob", &format!("{sha}:plan.md")])
        .current_dir(&f.hall)
        .output()
        .unwrap()
        .stdout;
    assert_eq!(blob, crlf, "the snapshot holds the bytes as written");
    let dest = f.dir.join("restored");
    System.restore_snapshot(&f.hall, &sha, &dest).unwrap();

    assert_eq!(std::fs::read(dest.join("plan.md")).unwrap(), crlf);
    assert!(
        System
            .snapshot_tree_matches(&f.hall, &f.source, PORTABLE, &sha)
            .unwrap()
    );
}
