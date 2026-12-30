//! Delivering a feature planned in Linear.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::linear_support::{Hall, abc};

const PREVIEW: [&str; 4] = ["feature", "deliver", "export", "--preview"];

#[test]
fn a_text_that_moved_blocks_the_preview_and_the_apply() {
    let hall = Hall::approved();
    crate::common::record_memory_review(&hall.root, "export");
    let blockers = hall.run(&PREVIEW, 0)["blockers"].to_string();
    assert!(!blockers.contains("linear."), "{blockers}");

    hall.linear.set(&abc("Write a CSV.", "One line per item."));
    let preview = hall.run(&PREVIEW, 0);
    let blockers = preview["blockers"].to_string();
    assert!(blockers.contains("linear.changed"), "{blockers}");
    let show = "`ivar plan refresh export --check` shows the difference";
    assert!(blockers.contains(show), "{blockers}");
    let fingerprint = preview["preview"]["fingerprint"].as_str().unwrap();
    let apply = ["feature", "deliver", "export", "--fingerprint", fingerprint];
    assert_eq!(hall.run(&apply, 2)["code"], "linear.changed");
}

#[test]
fn the_flag_belongs_to_the_apply() {
    let hall = Hall::approved();
    crate::common::record_memory_review(&hall.root, "export");
    hall.linear.fail(Some(500));
    let preview = hall.run(&PREVIEW, 0);
    let fingerprint = preview["preview"]["fingerprint"].as_str().unwrap();
    let apply = ["feature", "deliver", "export", "--fingerprint", fingerprint];
    assert_eq!(hall.run(&apply, 2)["code"], "linear.unreachable");
    let skip = ["--skip-linear-check", "Linear is down"];
    crate::common::ivar()
        .current_dir(&hall.root)
        .args([&PREVIEW[..], &skip[..]].concat())
        .assert()
        .code(2);
    assert_eq!(hall.skipped(), 0, "the preview records nothing");
    hall.run(&[&apply[..], &skip[..]].concat(), 0);
    assert_eq!(hall.skipped(), 1);
}
