//! `ivar feature create --issue`: a feature planned from a Linear issue.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::json;

use super::linear_support::{Hall, abc};

const CREATE: [&str; 5] = ["feature", "create", "export", "--issue", "abc-1"];

#[test]
fn a_feature_from_an_issue_starts_with_its_text_and_shows_where_it_came_from() {
    let hall = Hall::new();
    // An earlier copy, left by a creation that failed, open in an editor.
    let earlier = "# Export\n\n> Copied from Linear: ABC-1\n";
    hall.write("requirements.md", earlier);
    let path = hall.root.join(".ivar/features/export/requirements.md");
    let being_read = std::fs::File::open(path).unwrap();

    let created = hall.run(&CREATE, 0);

    assert_eq!(std::io::read_to_string(being_read).unwrap(), earlier);
    assert_eq!(created["linear"]["issue"], "ABC-1");
    let requirements = hall.read("requirements.md");
    assert!(
        requirements.starts_with("# Export orders\n"),
        "{requirements}"
    );
    assert!(requirements.contains("Write a CSV."), "{requirements}");
    assert!(!hall.exists("plan.md"));
}

#[test]
fn the_short_path_copies_nothing() {
    let hall = Hall::new();
    hall.run(&[&CREATE[..], &["--short"]].concat(), 0);
    assert!(!hall.exists("requirements.md"));
    assert!(hall.exists("planning/linear.json"));
}

#[test]
fn an_issue_in_progress_or_with_a_feature_is_refused_and_leaves_no_feature() {
    let hall = Hall::new();
    let refused = hall.run(&["feature", "create", "export", "--issue", "abc"], 2);
    assert_eq!(refused["code"], "linear.invalid_issue");

    let mut started = abc("Write a CSV.", "One line per order.");
    started["status"] = json!("In Progress");
    started["statusType"] = json!("started");
    hall.linear.set(&started);

    assert_eq!(hall.run(&CREATE, 2)["code"], "linear.issue_in_use");
    assert!(!hall.exists(""), "the refusal leaves no directory");

    hall.linear.set(&abc("Write a CSV.", "One line per order."));
    hall.run(&CREATE, 0);
    let calls = hall.calls();
    let refused = hall.run(&["feature", "create", "other", "--issue", "ABC-1"], 2);
    assert_eq!(refused["code"], "linear.issue_taken");
    assert_eq!(
        hall.calls(),
        calls,
        "the hall knows it without asking Linear"
    );
}

#[test]
fn the_name_of_a_feature_is_taken_only_for_another_issue() {
    let hall = Hall::linked();

    let refused = hall.run(&CREATE, 2);
    assert_eq!(refused["code"], "linear.issue_taken");
    let what = refused["what"].as_str().unwrap();
    assert!(what.contains("`export`"), "{what}");

    let other = hall.run(&["feature", "create", "export", "--issue", "ABC-9"], 2);
    assert_eq!(other["code"], "feature.already_exists");
}

#[test]
fn a_linear_that_cannot_be_read_leaves_no_feature() {
    let hall = Hall::new();
    hall.linear.fail(Some(500));
    assert_eq!(hall.run(&CREATE, 2)["code"], "linear.unreachable");
    assert!(!hall.exists(""), "the refusal leaves no directory");
    hall.linear.fail(None);
    hall.run(&CREATE, 0);
}

#[test]
fn text_written_here_before_the_feature_is_not_overwritten() {
    let hall = Hall::new();
    hall.write("requirements.md", "# Requirements\n\nMine.\n");
    assert_eq!(hall.run(&CREATE, 2)["code"], "linear.local_text");
    assert_eq!(hall.read("requirements.md"), "# Requirements\n\nMine.\n");
}

#[test]
fn a_feature_planned_on_disk_never_asks_linear() {
    let hall = Hall::new();
    let created = hall.run(&["feature", "create", "export"], 0);
    assert!(created.get("linear").is_none());
    hall.run(&["plan", "create", "export"], 0);
    hall.run(&["plan", "approve", "export", "requirements"], 0);
    assert_eq!(hall.linear.requests().len(), 0);
    assert!(!hall.exists("planning/linear.json"));
}

#[test]
fn a_creation_from_an_issue_that_stopped_halfway_does_not_become_a_disk_feature() {
    let hall = Hall::linked();
    // What is on disk when the feature record, written last, could not be.
    std::fs::remove_file(hall.root.join(".ivar/features/export/feature.json")).unwrap();

    let refused = hall.run(&["feature", "create", "export"], 2);

    assert_eq!(refused["code"], "linear.unfinished_create");
    assert!(!hall.exists("feature.json"));
    let command = refused["fix_actions"][0]["command"].as_str().unwrap();
    assert_eq!(command, "ivar feature create export --issue ABC-1");
    hall.run(&CREATE, 0);
}
