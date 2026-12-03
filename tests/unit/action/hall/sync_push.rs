#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

//! `sync_hall` when it must skip, its push, and the conflicts its rules settle.

use super::*;

// -- when nothing may be committed -----------------------------------------

fn assert_skipped_once(sync: &HallSync, why: &str) {
    assert_eq!(codes(sync), ["hall.commit_skipped"], "{:?}", sync.warnings);
    assert!(
        sync.warnings[0].what.contains(why),
        "{}",
        sync.warnings[0].what
    );
    assert!(!sync.operation_committed && !sync.general_committed && !sync.pushed);
}

#[test]
fn a_hall_that_is_not_a_git_repository_is_skipped_once() {
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root.clone());
    init(
        &ctx,
        &InitInput {
            path: Utf8PathBuf::from("."),
            name: None,
            provider: None,
            git: false,
            origin: None,
        },
    )
    .unwrap();
    let paths = vec![Utf8PathBuf::from("ivar.json")];

    let sync = sync_hall(
        &Layout::at(root.clone()),
        &System,
        &operation(&paths, "chore: op"),
    );

    assert_skipped_once(&sync, "not a git repository");
    assert!(!root.join(".git").exists());
}

#[test]
fn a_detached_head_is_skipped_once() {
    let f = fixture();
    run(&f.root, &["checkout", "--detach"]);
    write(&f.root, "x.md", "x\n");
    let paths = vec![Utf8PathBuf::from("x.md")];

    let sync = sync_hall(&f.layout, &System, &operation(&paths, "chore: op"));

    assert_skipped_once(&sync, "detached");
    assert_eq!(run(&f.root, &["status", "--porcelain"]), "?? x.md");
}

/// Both sides change `clash.md`: the other machine's version is on the remote,
/// the hall's is a local commit.
pub(super) fn diverge(f: &Fixture) {
    write(&f.root, "clash.md", "base\n");
    run(&f.root, &["add", "-A"]);
    run(&f.root, &["commit", "-m", "base"]);
    run(&f.root, &["push", "origin", "main"]);
    push_from_other(f, "clash.md", "remote\n");
    write(&f.root, "clash.md", "local\n");
    run(&f.root, &["add", "-A"]);
    run(&f.root, &["commit", "-m", "local clash"]);
}

#[test]
fn a_merge_in_progress_is_skipped_once() {
    let f = fixture();
    diverge(&f);
    run(&f.root, &["fetch", "origin"]);
    let (ok, ..) = run_raw(&f.root, &["merge", "origin/main"]);
    assert!(!ok);
    write(&f.root, "unrelated.md", "u\n");

    let sync = sync_manual(&f);

    assert_skipped_once(&sync, "merge");
}

#[test]
fn a_rebase_in_progress_is_skipped_once() {
    let f = fixture();
    diverge(&f);
    run(&f.root, &["fetch", "origin"]);
    let (ok, ..) = run_raw(&f.root, &["rebase", "origin/main"]);
    assert!(!ok);

    let sync = sync_manual(&f);

    assert_skipped_once(&sync, "rebase");
}

#[test]
fn a_cherry_pick_in_progress_is_skipped_once() {
    let f = fixture();
    diverge(&f);
    run(&f.root, &["fetch", "origin"]);
    run(&f.root, &["reset", "--hard", "origin/main"]);
    let picked = {
        run(&f.root, &["checkout", "-q", "-b", "side", "HEAD~1"]);
        write(&f.root, "clash.md", "side\n");
        run(&f.root, &["commit", "-qam", "side clash"]);
        let sha = run(&f.root, &["rev-parse", "HEAD"]);
        run(&f.root, &["checkout", "-q", "main"]);
        sha
    };
    let (ok, ..) = run_raw(&f.root, &["cherry-pick", &picked]);
    assert!(!ok);

    let sync = sync_manual(&f);

    assert_skipped_once(&sync, "cherry-pick");
}

// -- the push -----------------------------------------------------------------

#[test]
fn commits_from_an_earlier_failed_attempt_are_pushed_without_new_changes() {
    let f = fixture();
    write(&f.root, "earlier.md", "e\n");
    run(&f.root, &["add", "-A"]);
    run(&f.root, &["commit", "-m", "earlier"]);

    let sync = sync_manual(&f);

    assert!(sync.pushed && !sync.general_committed);
    assert!(sync.warnings.is_empty());
    assert_eq!(
        run(&f.remote, &["rev-parse", "main"]),
        run(&f.root, &["rev-parse", "HEAD"])
    );
}

#[test]
fn a_hall_without_an_upstream_commits_and_warns_that_the_push_was_skipped() {
    let f = fixture();
    run(&f.root, &["branch", "--unset-upstream"]);
    write(&f.root, "x.md", "x\n");

    let sync = sync_manual(&f);

    assert!(sync.general_committed && !sync.pushed);
    assert_eq!(codes(&sync), ["hall.push_skipped"]);
}

#[test]
fn an_unreachable_remote_is_a_warning_and_the_commits_stay_local() {
    let f = fixture();
    run(
        &f.root,
        &[
            "remote",
            "set-url",
            "origin",
            f.root.parent().unwrap().join("no-such-remote.git").as_str(),
        ],
    );
    write(&f.root, "x.md", "x\n");

    let sync = sync_manual(&f);

    assert!(sync.general_committed && !sync.pushed);
    assert_eq!(codes(&sync), ["hall.push_failed"]);
    assert_eq!(subjects(&f.root, "HEAD")[0], GENERAL_MESSAGE);
}

#[test]
fn a_remote_that_is_ahead_is_pulled_with_a_rebase_and_pushed_without_force() {
    let f = fixture();
    push_from_other(&f, "from-other.md", "o\n");
    write(&f.root, "mine.md", "m\n");

    let sync = sync_manual(&f);

    assert!(sync.general_committed && sync.pushed, "{sync:?}");
    assert!(sync.warnings.is_empty(), "{:?}", sync.warnings);
    let log = subjects(&f.root, "HEAD");
    assert_eq!(log[0], GENERAL_MESSAGE);
    assert_eq!(log[1], "other machine");
    assert_eq!(
        run(&f.remote, &["rev-parse", "main"]),
        run(&f.root, &["rev-parse", "HEAD"])
    );
    // A rebase, not a merge: history stays linear.
    assert!(run(&f.root, &["rev-list", "--merges", "HEAD"]).is_empty());
}

// -- conflicts ----------------------------------------------------------------

#[test]
fn a_conflict_in_the_skill_state_keeps_the_remotes_copy() {
    let f = fixture();
    write(
        &f.root,
        ".ivar/skills/state.json",
        "{\"installations\":{}}\n",
    );
    run(&f.root, &["add", "-A"]);
    run(&f.root, &["commit", "-m", "state"]);
    run(&f.root, &["push", "origin", "main"]);
    push_from_other(
        &f,
        ".ivar/skills/state.json",
        "{\"installations\":{},\"from\":\"remote\"}\n",
    );
    write(
        &f.root,
        ".ivar/skills/state.json",
        "{\"installations\":{},\"from\":\"local\"}\n",
    );
    write(&f.root, "mine.md", "m\n");

    let sync = sync_manual(&f);

    assert!(sync.pushed, "{sync:?}");
    assert!(sync.warnings.is_empty(), "{:?}", sync.warnings);
    assert!(read(&f.root, ".ivar/skills/state.json").contains("remote"));
    assert!(run(&f.root, &["status", "--porcelain"]).is_empty());
    assert!(!crate::git::read::is_rebase_in_progress(&f.root));
    assert_eq!(
        run(&f.remote, &["rev-parse", "main"]),
        run(&f.root, &["rev-parse", "HEAD"])
    );
    assert!(read(&f.root, "mine.md").contains('m'));
}

#[test]
fn a_dated_run_file_with_the_same_content_keeps_one_copy() {
    let f = fixture();
    push_from_other(&f, "reports/memory-health/2026-11-09.md", "same\n");
    write(&f.root, "reports/memory-health/2026-11-09.md", "same\n");
    write(&f.root, "mine.md", "m\n");

    let sync = sync_manual(&f);

    assert!(sync.pushed, "{sync:?}");
    assert!(sync.warnings.is_empty(), "{:?}", sync.warnings);
    let files = run(&f.root, &["ls-files", "reports"]);
    assert_eq!(files, "reports/memory-health/2026-11-09.md");
}

#[test]
fn a_dated_run_file_with_other_content_keeps_the_remotes_and_saves_the_locals_beside_it() {
    let f = fixture();
    write(&f.root, "reports/memory-health/2026-11-09.md", "base\n");
    run(&f.root, &["add", "-A"]);
    run(&f.root, &["commit", "-m", "base report"]);
    run(&f.root, &["push", "origin", "main"]);
    push_from_other(&f, "reports/memory-health/2026-11-09.md", "remote run\n");
    write(
        &f.root,
        "reports/memory-health/2026-11-09.md",
        "local run\n",
    );
    write(
        &f.root,
        "brand/metricas/2026-11-09.json",
        "{\"local\":true}\n",
    );

    let sync = sync_manual(&f);

    assert!(sync.pushed, "{sync:?}");
    assert!(sync.warnings.is_empty(), "{:?}", sync.warnings);
    assert_eq!(
        read(&f.root, "reports/memory-health/2026-11-09.md"),
        "remote run\n"
    );
    let saved: Vec<String> = run(&f.root, &["ls-files", "reports"])
        .lines()
        .filter(|path| path.contains("2026-11-09-"))
        .map(str::to_owned)
        .collect();
    assert_eq!(saved.len(), 1, "{saved:?}");
    assert!(saved[0].ends_with(".md"));
    assert_eq!(read(&f.root, &saved[0]), "local run\n");
    assert_eq!(
        run(&f.remote, &["rev-parse", "main"]),
        run(&f.root, &["rev-parse", "HEAD"])
    );
    // The other file in the same commit was not a conflict and still went up.
    assert!(
        run(&f.remote, &["ls-tree", "-r", "--name-only", "main"])
            .contains("brand/metricas/2026-11-09.json")
    );
}

#[test]
fn a_conflict_anywhere_else_aborts_the_rebase_and_restores_the_hall() {
    let f = fixture();
    write(&f.root, "notes.md", "base\n");
    run(&f.root, &["add", "-A"]);
    run(&f.root, &["commit", "-m", "base notes"]);
    run(&f.root, &["push", "origin", "main"]);
    push_from_other(&f, "notes.md", "remote prose\n");
    write(&f.root, "notes.md", "local prose\n");
    write(&f.root, "extra.md", "extra\n");
    let remote_before = run(&f.remote, &["rev-parse", "main"]);

    let sync = sync_manual(&f);

    assert_eq!(codes(&sync), ["hall.push_failed"], "{:?}", sync.warnings);
    assert!(sync.warnings[0].what.contains("notes.md"));
    assert!(!sync.pushed);
    assert!(!crate::git::read::is_rebase_in_progress(&f.root));
    // As before the pull: both commits are local, on the old base, files intact.
    let log = subjects(&f.root, "HEAD");
    assert_eq!(log[0], GENERAL_MESSAGE);
    assert_eq!(log[1], "base notes");
    assert!(!log.contains(&"other machine".to_owned()));
    assert_eq!(read(&f.root, "notes.md"), "local prose\n");
    assert!(run(&f.root, &["status", "--porcelain"]).is_empty());
    assert_eq!(run(&f.remote, &["rev-parse", "main"]), remote_before);
}
