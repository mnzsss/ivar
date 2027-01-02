#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use camino::Utf8PathBuf;

use super::*;
use crate::action::memory::hall_sync::TEST_IVAR_PROGRAM;
use crate::action::memory::preference_state::{record_baseline, take_notice};
use crate::git::System;
use crate::test_support::{git as sh, seeded_hall};

const NOW: i64 = 1_800_000_000;
const PAGE: &str = "docs/memory/preference/plan.md";

struct Fixture {
    _guard: tempfile::TempDir,
    layout: Layout,
    dir: Utf8PathBuf,
    other: Utf8PathBuf,
}

fn fixture() -> Fixture {
    let (guard, root) = seeded_hall();
    let parent = root.parent().unwrap().to_owned();
    let remote = parent.join("remote.git");
    sh(
        &parent,
        &[
            "init",
            "--bare",
            "--initial-branch",
            "main",
            remote.as_str(),
        ],
    );
    sh(&root, &["init", "-q", "--initial-branch", "main"]);
    write(&root, "Plan first.");
    sh(&root, &["add", "-A"]);
    sh(&root, &["commit", "-qm", "first"]);
    sh(&root, &["remote", "add", "origin", remote.as_str()]);
    sh(&root, &["push", "-q", "-u", "origin", "main"]);
    let other = parent.join("other");
    sh(&parent, &["clone", "-q", remote.as_str(), other.as_str()]);
    let layout = Layout::at(root);
    let dir = preference_state_dir(None, &layout);
    Fixture {
        _guard: guard,
        layout,
        dir,
        other,
    }
}

fn write(root: &Utf8Path, body: &str) {
    let path = root.join(PAGE);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, format!("---\ntitle: Plan\n---\n{body}\n")).unwrap();
}

fn push(f: &Fixture, body: &str) {
    write(&f.other, body);
    sh(&f.other, &["commit", "-qam", body]);
    sh(&f.other, &["push", "-q", "origin", "main"]);
}

fn call(f: &Fixture, agent: &str) -> Option<String> {
    take_notice(&f.layout, &f.dir, agent, &[], true, NOW)
}

fn set_manifest(layout: &Layout, key: &str, value: serde_json::Value) {
    let path = layout.manifest();
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest[key] = value;
    std::fs::write(&path, manifest.to_string()).unwrap();
}

#[test]
fn a_linked_state_directory_cannot_redirect_cache_cleanup() {
    let f = fixture();
    push(&f, "Plan in issues.");
    let target = f.other.join(".git");
    fs::ensure_dir(f.dir.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&target, &f.dir).unwrap();
    let marker = target.join("objects/keep");
    std::fs::write(&marker, "mine").unwrap();
    record_baseline(&f.layout, &f.dir, "a", NOW);
    assert_eq!(call(&f, "a"), None);
    assert!(!target.join("agents.lock").exists());
    assert_eq!(fetch_into(&f.layout, &f.dir, &System, NOW).unwrap(), 0);
    assert_eq!(std::fs::read_to_string(marker).unwrap(), "mine");
}

#[test]
fn a_remote_change_is_told_once_and_not_again_after_the_pull() {
    let f = fixture();
    record_baseline(&f.layout, &f.dir, "a", NOW);
    push(&f, "Plan in issues.");

    fetch_into(&f.layout, &f.dir, &System, NOW).unwrap();

    let notice = call(&f, "a").unwrap();
    assert!(
        notice.contains(
            "on the remote, not on this machine yet: changed: Plan (shared): Plan in issues."
        ),
        "{notice}"
    );
    assert_eq!(call(&f, "a"), None);
    assert_eq!(call(&f, "subagent").as_deref(), Some(notice.as_str()));
    assert_eq!(call(&f, "subagent"), None);

    sh(f.layout.root(), &["pull", "-q", "--rebase"]);
    assert_eq!(
        call(&f, "a"),
        None,
        "the pull brought what was already told"
    );

    write(f.layout.root(), "Plan first.");
    let notice = call(&f, "a").unwrap();
    assert_eq!(
        notice.lines().skip(1).collect::<Vec<_>>(),
        ["changed: Plan (shared): Plan first."]
    );
}

#[test]
fn an_entry_stops_counting_once_the_local_page_changes() {
    let f = fixture();
    push(&f, "Plan in issues.");
    fetch_into(&f.layout, &f.dir, &System, NOW).unwrap();
    write(f.layout.root(), "Plan my own way.");
    record_baseline(&f.layout, &f.dir, "a", NOW);

    assert_eq!(call(&f, "a"), None);
}

#[test]
fn a_page_deleted_on_the_remote_is_told_as_removed() {
    let f = fixture();
    record_baseline(&f.layout, &f.dir, "a", NOW);
    sh(&f.other, &["rm", "-q", PAGE]);
    sh(&f.other, &["commit", "-qm", "drop"]);
    sh(&f.other, &["push", "-q", "origin", "main"]);

    fetch_into(&f.layout, &f.dir, &System, NOW).unwrap();

    assert!(call(&f, "a").unwrap().contains(&format!(
        "on the remote, not on this machine yet: removed: {PAGE}"
    )));
    sh(f.layout.root(), &["pull", "-q", "--rebase"]);
    assert_eq!(call(&f, "a"), None);
}

#[test]
fn a_remote_that_does_not_answer_keeps_what_was_known() {
    let f = fixture();
    push(&f, "Plan in issues.");
    fetch_into(&f.layout, &f.dir, &System, NOW).unwrap();
    let known = std::fs::read(f.dir.join("incoming.json")).unwrap();

    sh(
        f.layout.root(),
        &["remote", "set-url", "origin", "/nowhere/remote.git"],
    );
    assert!(fetch_into(&f.layout, &f.dir, &System, NOW).is_err());

    assert_eq!(std::fs::read(f.dir.join("incoming.json")).unwrap(), known);
}

#[test]
fn a_cached_remote_change_expires_even_if_a_later_poll_fails() {
    let f = fixture();
    let expiry = "2027-02-01T00:00:00Z";
    let at = epoch_secs_from_rfc3339(expiry).unwrap();
    std::fs::write(
        f.other.join(PAGE),
        format!("---\ntitle: Plan\nexpires_at: {expiry}\n---\nPlan in issues.\n"),
    )
    .unwrap();
    sh(&f.other, &["commit", "-qam", "expiring preference"]);
    sh(&f.other, &["push", "-q", "origin", "main"]);
    assert_eq!(fetch_into(&f.layout, &f.dir, &System, at - 1).unwrap(), 1);
    assert!(take_notice(&f.layout, &f.dir, "early", &[], true, at - 1).is_some());

    sh(
        f.layout.root(),
        &["remote", "set-url", "origin", "/nowhere/remote.git"],
    );
    assert!(fetch_into(&f.layout, &f.dir, &System, at).is_err());
    assert_eq!(take_notice(&f.layout, &f.dir, "late", &[], true, at), None);
}

#[test]
fn a_branch_without_an_upstream_asks_no_remote() {
    let f = fixture();
    sh(f.layout.root(), &["branch", "--unset-upstream"]);
    sh(
        f.layout.root(),
        &["remote", "set-url", "origin", "/nowhere/remote.git"],
    );

    // An unreachable remote would fail if it were contacted.
    assert_eq!(fetch_into(&f.layout, &f.dir, &System, NOW).unwrap(), 0);
}

#[test]
fn cached_notices_apply_only_to_the_branch_and_upstream_that_were_checked() {
    let f = fixture();
    push(&f, "Plan in issues.");
    fetch_into(&f.layout, &f.dir, &System, NOW).unwrap();

    let root = f.layout.root();
    sh(root, &["switch", "-c", "other"]);
    assert_eq!(fetch_into(&f.layout, &f.dir, &System, NOW).unwrap(), 0);
    assert_eq!(call(&f, "a"), None);

    sh(root, &["branch", "--set-upstream-to=origin/main"]);
    assert_eq!(call(&f, "a"), None);

    sh(root, &["switch", "main"]);
    sh(root, &["update-ref", "refs/remotes/origin/other", "HEAD"]);
    sh(root, &["branch", "--set-upstream-to=origin/other"]);
    assert_eq!(call(&f, "a"), None);

    sh(root, &["branch", "--set-upstream-to=origin/main"]);
    assert!(call(&f, "a").unwrap().contains("Plan in issues."));
}

#[test]
fn a_fetch_starts_at_most_once_every_ten_minutes() {
    let f = fixture();
    let _ivar =
        crate::infra::proc::redirect_on_this_thread(TEST_IVAR_PROGRAM, proc::Command::new("true"));
    // detach_to_log creates the log before spawning, so there is no wait.
    let log = f.dir.join("fetch.log");
    let root = f.layout.root();

    start_if_due(&f.layout, &f.dir, root, NOW);
    assert!(log.exists());

    std::fs::remove_file(&log).unwrap();
    start_if_due(&f.layout, &f.dir, root, NOW + 599);
    assert!(!log.exists(), "the stamp is fresh");

    start_if_due(&f.layout, &f.dir, root, NOW + 600);
    assert!(log.exists());
}

#[test]
fn a_hall_that_turns_the_automatic_sync_off_starts_no_fetch() {
    for key in ["auto_push", "auto_commit"] {
        let f = fixture();
        set_manifest(&f.layout, key, serde_json::json!(false));
        start_if_due(&f.layout, &f.dir, f.layout.root(), NOW);
        assert!(!f.dir.join("fetch.log").exists(), "{key}");

        sh(
            f.layout.root(),
            &["remote", "set-url", "origin", "/nowhere/remote.git"],
        );
        assert_eq!(
            fetch_into(&f.layout, &f.dir, &System, NOW).unwrap(),
            0,
            "{key}"
        );
    }
}

#[test]
fn a_state_that_cannot_be_written_starts_no_fetch() {
    let f = fixture();
    let blocked = f.layout.root().join("blocked");
    std::fs::write(&blocked, "a file where the directory goes").unwrap();
    start_if_due(&f.layout, &blocked, f.layout.root(), NOW);
    assert_eq!(
        std::fs::read_to_string(&blocked).unwrap(),
        "a file where the directory goes"
    );
}

#[test]
fn an_agent_writable_cache_cannot_add_lines_or_terminal_controls() {
    let f = fixture();
    fs::ensure_dir(&f.dir).unwrap();
    let incoming = Incoming {
        source: IncomingSource::read(f.layout.root(), &System)
            .unwrap()
            .unwrap(),
        pages: vec![IncomingPage {
            path: PAGE.to_owned(),
            local_sha256: local_hash(&f.layout, PAGE).unwrap(),
            sha256: Some(hash::text("different")),
            expires_at: None,
            rank: 0,
            line: format!("changed: \x1b[1mPlan\n\u{2028}{}", "x".repeat(1000)),
        }],
    };
    fs::write_atomic(
        &f.dir.join("incoming.json"),
        &serde_json::to_vec(&incoming).unwrap(),
    )
    .unwrap();

    let notice = call(&f, "a").unwrap();
    let lines: Vec<_> = notice.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(!lines[1].chars().any(char::is_control));
    assert_eq!(lines[1].chars().count(), 700);
    assert!(lines[1].ends_with('…'));
}
