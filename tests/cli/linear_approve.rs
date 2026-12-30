//! The approval gates of a feature planned in Linear.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::json;

use super::linear_support::{Hall, abc};

const APPROVE: [&str; 4] = ["plan", "approve", "export", "requirements"];
const SKIP: [&str; 2] = ["--skip-linear-check", "Linear is down"];

#[test]
fn a_gate_is_approved_only_on_the_text_linear_has_now() {
    let hall = Hall::linked();
    hall.linear
        .set(&abc("Write an XLSX.", "One line per order."));

    let refused = hall.run(&APPROVE, 2);
    assert_eq!(refused["code"], "linear.changed");
    let actual = refused["actual"].as_str().unwrap();
    assert!(actual.contains("+Write an XLSX."), "{actual}");
    assert_eq!(refused["details"]["files"], json!(["requirements.md"]));
    let skip = [&APPROVE[..], &SKIP[..]].concat();
    assert_eq!(hall.run(&skip, 2)["code"], "linear.changed");

    hall.run(&["plan", "refresh", "export"], 0);
    hall.run(&APPROVE, 0);
    // Work moving on in Linear is not a change of the text.
    let mut moved = abc("Write an XLSX.", "One line per order.");
    moved["statusType"] = json!("started");
    hall.linear.set(&moved);
    hall.run(&APPROVE, 0);
}

#[test]
fn going_on_without_linear_takes_a_reason_and_leaves_a_record() {
    let hall = Hall::linked();
    hall.linear.fail(Some(500));
    assert_eq!(hall.run(&APPROVE, 2)["code"], "linear.unreachable");

    hall.run(&[&APPROVE[..], &SKIP[..]].concat(), 0);

    let status = hall.run(&["plan", "status", "export"], 0);
    assert_eq!(status["linear"]["skipped_checks"], 1);
}

#[test]
fn plan_create_writes_only_what_belongs_on_disk() {
    let hall = Hall::linked();
    let created = hall.run(&["plan", "create", "export"], 0);
    assert_eq!(created["created"], json!(["plan"]));
    let refused = hall.run(&["plan", "create", "export", "analysis"], 2);
    assert_eq!(refused["code"], "linear.analysis_not_attached");
}

#[test]
fn a_short_path_has_one_gate_and_can_grow_requirements() {
    let hall = Hall::new();
    hall.run(
        &["feature", "create", "export", "--issue", "ABC-1", "--short"],
        0,
    );
    hall.write("plan.md", "# Export\n\n<!-- linear:ABC-1 -->\n<!-- /linear -->\n\n<!-- linear:ABC-2 -->\n<!-- /linear -->\n");
    hall.run(&["plan", "refresh", "export"], 0);
    hall.run(&["plan", "approve", "export", "plan"], 0);

    hall.run(&["plan", "create", "export", "requirements"], 0);
    assert_eq!(hall.run(&APPROVE, 2)["code"], "linear.changed");
    hall.run(&["plan", "refresh", "export"], 0);
    assert!(hall.read("requirements.md").contains("Write a CSV."));
    hall.run(&APPROVE, 0);
}
