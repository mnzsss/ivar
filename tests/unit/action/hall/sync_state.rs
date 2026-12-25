#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

//! `sync_hall` options, its lock, and the state it reports.

use super::push::diverge;
use super::*;

// -- options and the lock -----------------------------------------------------

#[test]
fn auto_commit_off_stops_an_automatic_run_but_not_a_manual_one() {
    let f = fixture();
    set_manifest_flag(&f.layout, "auto_commit", false);
    run(&f.root, &["commit", "-qam", "manifest"]);
    run(&f.root, &["push", "origin", "main"]);
    write(&f.root, "x.md", "x\n");
    let paths = vec![Utf8PathBuf::from("x.md")];
    let automatic = SyncRequest {
        trigger: Trigger::Automatic,
        operation: Some(OperationCommit {
            paths: &paths,
            message: "chore: op",
        }),
    };

    let sync = sync_hall(&f.layout, &System, &automatic);

    assert!(!sync.operation_committed && !sync.general_committed && !sync.pushed);
    assert!(sync.warnings.is_empty());
    assert_eq!(run(&f.root, &["status", "--porcelain"]), "?? x.md");

    let manual = sync_manual(&f);
    assert!(manual.general_committed && manual.pushed, "{manual:?}");
}

#[test]
fn auto_push_off_commits_but_does_not_push_an_automatic_run() {
    let f = fixture();
    set_manifest_flag(&f.layout, "auto_push", false);
    write(&f.root, "x.md", "x\n");
    let before = run(&f.remote, &["rev-parse", "main"]);
    let automatic = SyncRequest {
        trigger: Trigger::Automatic,
        operation: None,
    };

    let sync = sync_hall(&f.layout, &System, &automatic);

    assert!(sync.general_committed && !sync.pushed);
    assert!(sync.warnings.is_empty(), "{:?}", sync.warnings);
    assert_eq!(run(&f.remote, &["rev-parse", "main"]), before);

    let manual = sync_manual(&f);
    assert!(manual.pushed, "a manual sync ignores auto_push");
}

#[test]
fn an_automatic_run_with_the_switches_absent_commits_and_pushes() {
    let f = fixture();
    write(&f.root, "x.md", "x\n");
    let automatic = SyncRequest {
        trigger: Trigger::Automatic,
        operation: None,
    };

    let sync = sync_hall(&f.layout, &System, &automatic);

    assert!(sync.general_committed && sync.pushed);
}

#[test]
fn a_second_run_that_cannot_take_the_lock_leaves_quietly() {
    let f = fixture();
    write(&f.root, "x.md", "x\n");
    let held = crate::infra::fs::try_lock_exclusive(&f.layout.hall_sync_lock())
        .unwrap()
        .expect("the lock is free");

    let sync = sync_manual(&f);

    assert!(sync.busy);
    assert!(sync.warnings.is_empty());
    assert!(!sync.general_committed);
    assert_eq!(run(&f.root, &["status", "--porcelain"]), "?? x.md");

    drop(held);
    assert!(sync_manual(&f).general_committed);
}

#[test]
fn a_lock_path_that_is_a_directory_reports_its_path_and_system_cause() {
    let f = fixture();
    write(&f.root, "x.md", "x\n");
    crate::infra::fs::ensure_dir(&f.layout.hall_sync_lock()).unwrap();

    let sync = sync_manual(&f);

    assert!(!sync.general_committed && !sync.pushed);
    assert_eq!(run(&f.root, &["status", "--porcelain"]), "?? x.md");
    let warning = sync
        .warnings
        .iter()
        .find(|warning| warning.code == "hall.commit_failed")
        .unwrap();
    assert!(
        warning
            .what
            .contains(&f.layout.hall_sync_lock().to_string())
    );
    assert!(warning.what.contains("Is a directory"), "{}", warning.what);
}

// -- state ---------------------------------------------------------------------

#[test]
fn the_state_reports_ahead_behind_and_a_stopped_operation() {
    let f = fixture();
    let state = sync_state(&f.layout, &System).unwrap();
    assert_eq!((state.ahead, state.behind), (0, 0));
    assert_eq!(state.branch.as_deref(), Some("main"));
    assert_eq!(state.upstream.as_ref().unwrap().name, "origin/main");

    diverge(&f);
    run(&f.root, &["fetch", "origin"]);
    let state = sync_state(&f.layout, &System).unwrap();
    assert_eq!((state.ahead, state.behind), (1, 1));
    assert!(state.diverged());
    assert_eq!(state.operation, None);

    let (ok, ..) = run_raw(&f.root, &["rebase", "origin/main"]);
    assert!(!ok);
    let state = sync_state(&f.layout, &System).unwrap();
    assert_eq!(state.operation, Some(crate::git::Operation::Rebase));
    assert!(state.skip_reason().is_some());
}

#[test]
fn the_state_of_a_directory_that_is_not_a_repository_is_an_answer_not_an_error() {
    let (_guard, root) = hall_root();

    let state = System.repo_state(&root).unwrap();

    assert!(!state.is_repository);
    assert_eq!(
        state.skip_reason(),
        Some(crate::git::SkipReason::NotARepository)
    );
}

#[test]
fn a_commit_whose_only_change_loses_to_the_remote_is_dropped_not_pushed_empty() {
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

    let sync = sync_manual(&f);

    assert!(sync.general_committed);
    assert!(!sync.pushed, "nothing of the local commit survives");
    assert!(sync.warnings.is_empty(), "{:?}", sync.warnings);
    assert!(read(&f.root, ".ivar/skills/state.json").contains("remote"));
    assert_eq!(
        run(&f.root, &["rev-parse", "HEAD"]),
        run(&f.remote, &["rev-parse", "main"])
    );
    assert!(!crate::git::read::is_rebase_in_progress(&f.root));
}
