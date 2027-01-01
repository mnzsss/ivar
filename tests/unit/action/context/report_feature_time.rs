//! Unit tests for the per-feature time measure.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use crate::domain::feature::{RunBaseline, RunId, RunStatus};
use crate::domain::name::{FeatureName, SessionId};
use crate::domain::provider::Provider;

fn at(minute: u32) -> String {
    format!("2026-01-01T00:{minute:02}:00Z")
}

fn run(id: &str, start: u32) -> RunReceipt {
    RunReceipt::start(
        RunId::new(format!("00000000-0000-0000-0000-0000000000{id}")).unwrap(),
        FeatureName::new("checkout").unwrap(),
        "plan.md",
        "fp",
        RunBaseline::default(),
        SessionId::new("00000000-0000-0000-0000-00000000000a").unwrap(),
        Provider::ClaudeCode,
        None,
        at(start),
    )
}

fn checkpoint(run: &mut RunReceipt, minute: u32, kind: CheckpointKind) {
    let mut c = run.checkpoints[0].clone();
    c.at = at(minute);
    c.kind = kind;
    run.checkpoints.push(c);
    run.updated_at = at(minute);
}

fn closed(id: &str, from: u32, to: u32) -> RunReceipt {
    let mut r = run(id, from);
    r.status = RunStatus::Succeeded;
    r.terminated_at = Some(at(to));
    r.updated_at = at(to);
    r
}

#[test]
fn no_run_has_no_time() {
    let m = measure(&[], Some(&[]));
    assert_eq!(m.time.observed_seconds, None);
    assert_eq!(m.gaps, vec![NO_RUN]);
}

#[test]
fn overlapping_runs_count_once() {
    let m = measure(&[closed("01", 0, 10), closed("02", 5, 20)], Some(&[]));
    assert_eq!(m.time.observed_seconds, Some(20 * 60));
    assert_eq!(m.time.rework_seconds, Some(0));
    assert_eq!(m.time.unclassified_seconds, Some(20 * 60));
}

#[test]
fn open_run_ends_at_last_event() {
    let mut r = run("01", 0);
    checkpoint(&mut r, 7, CheckpointKind::Wave);
    let m = measure(&[r], Some(&[]));
    assert_eq!(m.time.observed_seconds, Some(7 * 60));
    assert_eq!(m.time.open_intervals, 1);
    assert!(m.gaps.contains(&RUN_OPEN));
}

#[test]
fn waiting_runs_from_blocked_to_resumed() {
    let mut r = run("01", 0);
    checkpoint(&mut r, 2, CheckpointKind::Blocked);
    checkpoint(&mut r, 6, CheckpointKind::Resumed);
    r.status = RunStatus::Succeeded;
    r.terminated_at = Some(at(10));
    let m = measure(&[r], Some(&[]));
    assert_eq!(m.time.waiting_seconds, Some(4 * 60));
    assert_eq!(m.time.unclassified_seconds, Some(6 * 60));
}

#[test]
fn rework_is_estimated_minus_waiting() {
    let mut r = closed("01", 0, 20);
    checkpoint(&mut r, 5, CheckpointKind::Paused);
    checkpoint(&mut r, 8, CheckpointKind::Resumed);
    let retry = Retry {
        dates: Some(vec![at(4), at(12)]),
    };
    let m = measure(&[r], Some(&[retry]));
    assert_eq!(m.time.waiting_seconds, Some(3 * 60));
    assert_eq!(m.time.rework_seconds, Some(5 * 60));
    assert_eq!(m.time.unclassified_seconds, Some(12 * 60));
}

#[test]
fn unattributed_retry_is_null_never_zero() {
    let m = measure(&[closed("01", 0, 10)], Some(&[Retry { dates: None }]));
    assert_eq!(m.time.rework_seconds, None);
    assert_eq!(m.time.unclassified_seconds, None);
    assert_eq!(m.time.observed_seconds, Some(600));
    assert!(m.gaps.contains(&REWORK_UNATTRIBUTED));
}

#[test]
fn single_observation_cannot_estimate_rework() {
    let retry = Retry {
        dates: Some(vec![at(3)]),
    };
    let m = measure(&[closed("01", 0, 10)], Some(&[retry]));
    assert_eq!(m.time.rework_seconds, None);
}

#[test]
fn invalid_and_inverted_dates_reduce_coverage() {
    let mut bad = closed("01", 0, 10);
    bad.started_at = "yesterday".to_owned();
    let mut inverted = closed("02", 9, 3);
    inverted.terminated_at = Some(at(3));
    let m = measure(&[bad, inverted, closed("03", 0, 1)], Some(&[]));
    assert_eq!(m.time.observed_seconds, Some(60));
    assert!(m.gaps.contains(&RUN_DATES_INVALID));
}

#[test]
fn legacy_import_is_a_gap() {
    let mut r = closed("01", 0, 10);
    r.provenance = RunProvenance::LegacyImport;
    let m = measure(&[r], Some(&[]));
    assert_eq!(m.time.observed_seconds, None);
    assert_eq!(m.gaps, vec![RUN_LEGACY_IMPORT]);
}
