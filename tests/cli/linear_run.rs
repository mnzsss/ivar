//! A run of a feature planned in Linear follows the text that was approved.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::linear_support::{Hall, abc};

const START: [&str; 4] = ["feature", "execute", "start", "export"];
const WAVE: [&str; 8] = [
    "feature",
    "execute",
    "checkpoint",
    "export",
    "--wave",
    "1",
    "--summary",
    "Done.",
];
const SKIP: [&str; 2] = ["--skip-linear-check", "Linear is down"];

#[test]
fn a_run_starts_and_records_a_wave_only_on_the_approved_text() {
    let hall = Hall::approved();
    hall.linear.set(&abc("Write a CSV.", "One line per item."));
    for start in [START.to_vec(), [&START[..], &SKIP[..]].concat()] {
        assert_eq!(hall.run(&start, 2)["code"], "linear.changed");
    }
    let status = hall.run(&["feature", "execute", "status", "export"], 2);
    assert_eq!(status["code"], "execute.run_missing");

    hall.linear.set(&abc("Write a CSV.", "One line per order."));
    hall.run(&START, 0);
    hall.linear.set(&abc("Write a CSV.", "One line per item."));
    let resume = [&START[..], &["--resume"]].concat();
    assert_eq!(hall.run(&WAVE, 2)["code"], "linear.changed");
    assert_eq!(hall.run(&resume, 2)["code"], "linear.changed");

    // The way out: copy, approve, and accept the revision the run now sees.
    hall.run(&["plan", "refresh", "export"], 0);
    hall.run(&["plan", "approve", "export", "plan"], 0);
    assert_eq!(hall.run(&WAVE, 2)["code"], "execute.plan_diverged");
    hall.run(&["feature", "execute", "accept-revision", "export"], 0);
    hall.run(&resume, 0);
    hall.run(&WAVE, 0);
}

#[test]
fn a_run_goes_on_without_linear_when_a_person_says_so() {
    let hall = Hall::approved();
    hall.linear.fail(Some(500));
    assert_eq!(hall.run(&START, 2)["code"], "linear.unreachable");
    let start = [&START[..], &SKIP[..]].concat();
    hall.run(&start, 0);
    assert_eq!(hall.skipped(), 1);

    // A refused command compared nothing and did nothing: no record of it.
    assert_eq!(hall.run(&start, 2)["code"], "execute.run_active");
    let mut wave = [&WAVE[..], &SKIP[..]].concat();
    wave[5] = "9";
    assert_eq!(hall.run(&wave, 2)["code"], "execute.wave_not_in_plan");
    assert_eq!(hall.skipped(), 1);

    hall.run(&[&start[..], &["--resume"]].concat(), 0);
    assert_eq!(hall.skipped(), 2);
    wave[5] = "1";
    hall.run(&wave, 0);
    assert_eq!(hall.skipped(), 3);
}
