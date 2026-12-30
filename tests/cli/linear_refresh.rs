//! `ivar plan refresh`: the copy of a Linear issue follows Linear.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::json;

use super::linear_support::{Hall, abc};
use crate::common::fake_linear::task;

const REFRESH: [&str; 3] = ["plan", "refresh", "export"];

#[test]
fn a_new_text_is_written_and_only_the_gates_it_touches_need_approval() {
    let hall = Hall::approved();
    hall.linear.set(&abc("Write a CSV.", "One line per item."));

    let checked = hall.run(&["plan", "refresh", "export", "--check"], 1);
    assert_eq!(checked["written"], false);
    assert_eq!(checked["files"], json!(["tasks/01-csv.md"]));
    assert!(
        hall.read("tasks/01-csv.md")
            .contains("> One line per order.")
    );

    let path = hall.root.join(".ivar/features/export/tasks/01-csv.md");
    let being_read = std::fs::File::open(path).unwrap();
    let refreshed = hall.run(&REFRESH, 0);
    let whole = std::io::read_to_string(being_read).unwrap();
    assert!(whole.contains("> One line per order."), "{whole}");
    let diff = refreshed["diff"].as_str().unwrap();
    assert!(diff.contains("-> One line per order."), "{diff}");
    assert!(diff.contains("+> One line per item."), "{diff}");
    assert_eq!(refreshed["needs_approval"], json!(["plan"]));
    let packet = hall.read("tasks/01-csv.md");
    assert!(packet.contains("> One line per item."), "{packet}");
    assert!(
        packet.contains("- [ ] Write it"),
        "the rest of the packet stays"
    );

    assert_eq!(hall.run(&REFRESH, 0)["files"], json!([]));
}

#[test]
fn the_analysis_is_a_document_of_the_issue_named_once() {
    let hall = Hall::linked();
    let attach =
        |link: &str, code| hall.run(&["plan", "refresh", "export", "--analysis", link], code);
    let link = "https://linear.app/acme/document/analysis-0a1b2c3d4e5f";
    assert_eq!(attach(link, 2)["code"], "linear.analysis_not_attached");

    let mut issue = abc("Write a CSV.", "One line per order.");
    issue["documents"] = json!([{
        "id": "d-1", "title": "Analysis", "url": link, "trashed": false, "body": "Reuse the writer."
    }]);
    hall.linear.set(&issue);
    attach(link, 0);
    assert!(hall.read("analysis.md").contains("Reuse the writer."));

    issue["documents"][0]["body"] = json!("Write a new one.");
    hall.linear.set(&issue);
    hall.run(&REFRESH, 0);
    assert!(hall.read("analysis.md").contains("Write a new one."));
}

#[test]
fn a_task_with_no_packet_is_a_problem_the_refresh_reports() {
    let hall = Hall::linked();
    hall.write("plan.md", "# Export\n");
    let report = hall.run(&REFRESH, 1);
    let problems = report["warnings"].to_string();
    assert!(problems.contains("ABC-2 has no packet"), "{problems}");
    assert_eq!(report["files"], json!([]));

    let text = hall.text(&REFRESH, 1);
    assert!(!text.contains("equal to Linear"), "{text}");
    assert!(text.contains("by hand"), "{text}");
}

#[test]
fn a_packet_written_by_hand_is_approved_again_though_no_refresh_names_its_gate() {
    let hall = Hall::approved();
    let mut issue = abc("Write a CSV.", "One line per order.");
    let tasks = issue["subIssues"]["items"].as_array_mut().unwrap();
    tasks.push(task("ABC-3", "Write the header", "One name per column."));
    hall.linear.set(&issue);

    let refused = hall.run(&["plan", "approve", "export", "plan"], 2);
    assert_eq!(refused["code"], "linear.changed");
    let way_out = refused["fix_actions"][0]["what"].as_str().unwrap();
    for needle in ["`ivar plan status export`", "`needs-revision`"] {
        assert!(way_out.contains(needle), "{way_out}");
    }

    let packet = "### Task 2: Write the header\n\n<!-- linear:ABC-3 -->\n<!-- /linear -->\n";
    hall.write("tasks/02-header.md", packet);
    assert_eq!(hall.run(&REFRESH, 0)["needs_approval"], json!([]));
    let status = hall.run(&["plan", "status", "export"], 0);
    let gates = status["gates"].as_array().unwrap();
    let plan = gates.iter().find(|gate| gate["gate"] == "plan").unwrap();
    assert_eq!(plan["state"], "needs_revision");
}

#[test]
fn a_check_skipped_while_linear_answers_stays_recorded() {
    let hall = Hall::linked();
    let path = hall.root.join(".ivar/features/export/planning/linear.json");
    hall.linear.meanwhile(move || {
        let text = std::fs::read_to_string(&path).unwrap();
        let mut link: serde_json::Value = serde_json::from_str(&text).unwrap();
        link["skipped"] = json!([{
            "at": "2026-12-30T00:00:00Z", "command": "plan approve",
            "reason": "Linear is down", "cause": "linear.unreachable"
        }]);
        std::fs::write(&path, link.to_string()).unwrap();
    });
    hall.run(&REFRESH, 0);
    assert_eq!(hall.skipped(), 1);
}

#[test]
fn a_lost_link_comes_back_from_the_copy() {
    let hall = Hall::linked();
    std::fs::remove_file(hall.root.join(".ivar/features/export/planning/linear.json")).unwrap();
    hall.run(&REFRESH, 0);
    assert!(hall.exists("planning/linear.json"));
}

#[test]
fn a_feature_planned_on_disk_has_nothing_to_refresh() {
    let hall = Hall::new();
    hall.run(&["feature", "create", "export"], 0);
    assert_eq!(hall.run(&REFRESH, 2)["code"], "linear.not_linked");
    assert_eq!(hall.calls(), 0);
}
