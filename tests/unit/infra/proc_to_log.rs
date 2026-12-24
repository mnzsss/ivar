//! Unit tests for `crate::infra::proc::to_log`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::test_support::utf8_temp_dir;

#[test]
fn last_log_line_strips_control_characters_and_bounds_its_length() {
    let (_guard, dir) = utf8_temp_dir();
    let log = dir.join("setup.log");
    let long = "x".repeat(500);
    std::fs::write(
        &log,
        format!("first\n\u{1b}[31mpub get failed {long}\u{1b}[0m\n\n"),
    )
    .unwrap();

    let line = last_log_line(&log).unwrap();

    assert!(line.starts_with("[31mpub get failed"), "{line}");
    assert!(!line.contains('\u{1b}'));
    assert_eq!(line.chars().count(), 200);
}

#[test]
fn to_log_with_deadline_kills_a_child_that_overruns() {
    let (_guard, dir) = crate::test_support::utf8_temp_dir();
    let log = dir.join("out.log");
    let started = std::time::Instant::now();
    let finished = to_log_with_deadline(
        &Command::new("sh").args(["-c", "echo begun; sleep 30"]),
        &log,
        std::time::Duration::from_millis(300),
        &|_| false,
    )
    .unwrap();
    assert_eq!(finished, Finished::TimedOut);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "begun\n");
}

#[test]
fn to_log_with_deadline_reports_the_exit_code_and_closes_stdin() {
    let (_guard, dir) = crate::test_support::utf8_temp_dir();
    let log = dir.join("out.log");
    let finished = to_log_with_deadline(
        &Command::new("sh").args(["-c", "read line || echo eof; exit 3"]),
        &log,
        std::time::Duration::from_secs(5),
        &|_| false,
    )
    .unwrap();
    assert_eq!(finished, Finished::Exited(Some(3)));
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "eof\n");
}

#[test]
fn to_log_with_deadline_stops_as_soon_as_the_watcher_matches() {
    let (_guard, dir) = crate::test_support::utf8_temp_dir();
    let log = dir.join("out.log");
    let started = std::time::Instant::now();
    let finished = to_log_with_deadline(
        &Command::new("sh").args(["-c", "echo 'needs approval'; sleep 30"]),
        &log,
        std::time::Duration::from_secs(30),
        &|seen| seen.contains("approval"),
    )
    .unwrap();
    assert_eq!(finished, Finished::Stopped);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}

#[cfg(target_os = "linux")]
#[test]
fn a_process_group_deadline_kills_the_grandchildren_too() {
    let (_guard, dir) = utf8_temp_dir();
    let pidfile = dir.join("grandchild.pid");
    let finished = to_log_with_deadline(
        &Command::new("sh")
            .args(["-c", &format!("sleep 60 & echo $! > {pidfile}; wait")])
            .process_group(),
        &dir.join("out.log"),
        std::time::Duration::from_millis(300),
        &|_| false,
    )
    .unwrap();
    assert_eq!(finished, Finished::TimedOut);
    let pid = std::fs::read_to_string(&pidfile).unwrap();
    assert!(
        crate::test_support::process_is_gone(pid.trim()),
        "grandchild {pid} survived"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_grandchild_that_ignores_sigterm_outlives_its_leader_until_the_grace_ends() {
    let (_guard, dir) = utf8_temp_dir();
    let pidfile = dir.join("stubborn.pid");
    let started = std::time::Instant::now();
    let finished = to_log_with_deadline_and_grace(
        &Command::new("sh")
            .args([
                "-c",
                &format!("sh -c 'trap \"\" TERM; sleep 60' & echo $! > {pidfile}; wait"),
            ])
            .process_group(),
        &dir.join("out.log"),
        std::time::Duration::from_millis(300),
        &|_| false,
        std::time::Duration::from_secs(1),
        true,
    )
    .unwrap();
    assert_eq!(finished, Finished::TimedOut);
    let elapsed = started.elapsed();
    assert!(
        elapsed >= std::time::Duration::from_millis(1200),
        "SIGKILL came before the grace: {elapsed:?}"
    );
    assert!(elapsed < std::time::Duration::from_secs(4), "{elapsed:?}");
    let pid = std::fs::read_to_string(&pidfile).unwrap();
    assert!(
        crate::test_support::process_is_gone(pid.trim()),
        "stubborn {pid} survived"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_process_group_that_exits_cleanly_leaves_no_background_child() {
    let (_guard, dir) = utf8_temp_dir();
    let pidfile = dir.join("sleeper.pid");
    let finished = to_log_with_deadline(
        &Command::new("sh")
            .args(["-c", &format!("sleep 60 & echo $! > {pidfile}; exit 0")])
            .process_group(),
        &dir.join("out.log"),
        std::time::Duration::from_secs(10),
        &|_| false,
    )
    .unwrap();
    assert_eq!(finished, Finished::Exited(Some(0)));
    let pid = std::fs::read_to_string(&pidfile).unwrap();
    assert!(
        crate::test_support::process_is_gone(pid.trim()),
        "sleeper {pid} survived"
    );
}
