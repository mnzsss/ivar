#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::{Value, json};

use super::*;

fn task(id: &str, title: &str, description: &str) -> Value {
    json!({
        "identifier": id, "title": title, "description": description,
        "url": format!("https://linear.app/acme/issue/{id}/x"),
        "status": "Backlog", "statusType": "backlog",
        "trashed": false, "delegate": null, "relations": []
    })
}

/// ABC-1 with two tasks, ABC-2 and ABC-3, and one analysis document.
fn raw() -> Value {
    let mut issue = task(
        "ABC-1",
        "Export orders",
        "## Criteria\r\n\r\n* [x] writes the CSV",
    );
    issue["documents"] = json!([{
        "id": "d-1", "title": "Analysis", "trashed": false, "body": "Reuse the writer.",
        "url": "https://linear.app/acme/document/analysis-0a1b2c3d4e5f"
    }]);
    let mut second = task("ABC-3", "Say when it ends", "Show a notice.");
    second["relations"] = json!([
        {"relationType": "blockedBy", "issue": {"identifier": "ABC-2", "title": "CSV", "statusType": "backlog"}},
        {"relationType": "blockedBy", "issue": {"identifier": "XYZ-9", "title": "Login", "statusType": "backlog"}}
    ]);
    issue["subIssues"] = json!({
        "page": {"hasMore": false},
        "items": [task("ABC-2", "Write the CSV", "**Files:**\n- [ ] **Step 1: x**"), second]
    });
    issue
}

fn issue(raw: Value) -> Issue {
    serde_json::from_value(raw).unwrap()
}

fn packet(file: &str, id: &str) -> PacketSource {
    PacketSource {
        file: file.to_owned(),
        text: format!(
            "### Task\n<!-- linear:{id} -->\n<!-- /linear -->\n**Files:**\n- Create: `a.rs`\n"
        ),
    }
}

/// The files after a refresh, so a comparison starts with nothing to say.
fn refreshed(source: &Source<'_>) -> Files {
    let mut files = Files {
        plan: Some("# Plan\n".to_owned()),
        packets: vec![
            packet("01-csv.md", "ABC-2"),
            packet("02-notice.md", "ABC-3"),
        ],
        ..Files::default()
    };
    for change in source.compare(&files, Gate::Plan).changes {
        match change.file.as_str() {
            "requirements.md" => files.requirements = Some(change.new),
            "analysis.md" => files.analysis = Some(change.new),
            file => {
                let name = file.strip_prefix("tasks/").unwrap();
                files
                    .packets
                    .iter_mut()
                    .find(|packet| packet.file == name)
                    .unwrap()
                    .text = change.new;
            }
        }
    }
    files
}

fn source(issue: &Issue) -> Source<'_> {
    Source {
        issue,
        short: false,
        analysis: Some("d-1"),
    }
}

#[test]
fn an_identifier_or_a_link_names_the_issue() {
    assert_eq!(issue_id(" abc-12 ").as_deref(), Some("ABC-12"));
    let link = "https://linear.app/acme/issue/ABC-12/export-orders?x=1#c";
    assert_eq!(issue_id(link).as_deref(), Some("ABC-12"));
    for wrong in [
        "",
        "12",
        "ABC-",
        "-12",
        "A B-1",
        "https://linear.app/acme/project/x",
    ] {
        assert_eq!(issue_id(wrong), None, "{wrong}");
    }
}

#[test]
fn a_refresh_leaves_nothing_to_compare_and_progress_in_linear_changes_nothing() {
    let before = issue(raw());
    let files = refreshed(&source(&before));
    assert!(source(&before).compare(&files, Gate::Plan).is_empty());

    let mut moved = raw();
    moved["statusType"] = json!("canceled");
    moved["description"] = json!("## Criteria\n\n* [ ] writes the CSV");
    moved["subIssues"]["items"][0]["statusType"] = json!("completed");
    assert!(source(&issue(moved)).compare(&files, Gate::Plan).is_empty());
}

#[test]
fn the_copy_says_where_it_came_from() {
    let text = requirements(&issue(raw()));
    assert_eq!(
        copied_from(&text),
        Some("https://linear.app/acme/issue/ABC-1/x")
    );
    assert!(
        text.ends_with("## Criteria\n\n* [ ] writes the CSV\n"),
        "{text}"
    );
    assert_eq!(copied_from("# Requirements\n\nWritten by hand.\n"), None);
    assert_eq!(copied_from(&stub("u")), Some("u"));
}

#[test]
fn a_contract_goes_in_quoted_with_the_blockers_of_the_same_issue() {
    let issue = issue(raw());
    let files = refreshed(&source(&issue));
    let first = &files.packets[0].text;
    assert!(first.contains("> **Contract: Write the CSV** (https://linear.app/acme/issue/ABC-2/x)\n>\n> **Files:**\n> - [ ] **Step 1: x**\n<!-- /linear -->\n**Files:**\n- Create: `a.rs`\n"), "{first}");
    let second = &files.packets[1].text;
    assert!(second.contains("\n> Blocked by: ABC-2\n"), "{second}");
}

#[test]
fn a_new_text_a_new_blocker_and_an_edited_copy_are_changes() {
    let files = refreshed(&source(&issue(raw())));
    let changed = |raw: Value, files: &Files| -> Vec<String> {
        let issue = issue(raw);
        let found = source(&issue).compare(files, Gate::Plan);
        assert_eq!(found.problems, [""; 0]);
        found
            .changes
            .into_iter()
            .map(|change| change.file)
            .collect()
    };

    let mut text = raw();
    text["description"] = json!("Another goal.");
    assert_eq!(changed(text, &files), ["requirements.md"]);

    let mut blocker = raw();
    blocker["subIssues"]["items"][0]["relations"] = json!([
        {"relationType": "blockedBy", "issue": {"identifier": "ABC-3", "title": "x", "statusType": "backlog"}}
    ]);
    assert_eq!(changed(blocker, &files), ["tasks/01-csv.md"]);

    let mut edited = files;
    edited.analysis = Some("# Analysis\n\nMine.\n".to_owned());
    assert_eq!(changed(raw(), &edited), ["analysis.md"]);
}

#[test]
fn an_added_a_canceled_and_a_foreign_task_are_problems() {
    let files = refreshed(&source(&issue(raw())));
    let mut other = raw();
    other["subIssues"]["items"][1]["statusType"] = json!("canceled");
    let items = other["subIssues"]["items"].as_array_mut().unwrap();
    items.push(task("ABC-4", "Send it by mail", ""));
    let other = issue(other);
    assert_eq!(
        source(&other).compare(&files, Gate::Plan).problems,
        [
            "tasks/02-notice.md is for ABC-3, canceled or deleted",
            "ABC-4 has no packet: Send it by mail"
        ]
    );

    let mut files = files;
    files.packets[0].text = packet("01-csv.md", "XYZ-9").text;
    files.packets[1].text = "### Task\n<!-- linear:ABC-3 -->\n".to_owned();
    assert_eq!(
        source(&issue(raw())).compare(&files, Gate::Plan).problems,
        [
            "tasks/01-csv.md names XYZ-9, which is neither ABC-1 nor one of its sub-issues",
            "tasks/02-notice.md, line 2: the marker has no `<!-- /linear -->` after it",
            "ABC-2 has no packet: Write the CSV",
            "ABC-3 has no packet: Say when it ends"
        ]
    );
}

#[test]
fn a_gate_compares_only_its_own_text_and_what_comes_before_it() {
    let issue = issue(raw());
    let empty = Files::default();
    let files = |gate| -> Vec<String> {
        let found = source(&issue).compare(&empty, gate);
        found
            .changes
            .into_iter()
            .map(|change| change.file)
            .collect()
    };
    assert_eq!(files(Gate::Requirements), ["requirements.md"]);
    assert_eq!(files(Gate::Analysis), ["requirements.md", "analysis.md"]);
    assert_eq!(files(Gate::Plan), ["requirements.md", "analysis.md"]);
}

#[test]
fn a_feature_with_one_task_names_its_own_issue() {
    let mut raw = raw();
    raw["subIssues"]["items"] = json!([]);
    let issue = issue(raw);
    let source = Source {
        issue: &issue,
        short: true,
        analysis: None,
    };
    let mut files = Files {
        plan: Some("# Plan\n".to_owned()),
        ..Files::default()
    };
    assert_eq!(
        source.compare(&files, Gate::Plan).problems,
        ["plan.md has no contract: add `<!-- linear:ID -->` and `<!-- /linear -->`"]
    );

    files.plan = Some(
        "# Plan\n````\n```\n<!-- linear:ZZZ-1 -->\n```\n````\n<!-- linear:abc-1 -->\n<!-- /linear -->\n"
            .to_owned(),
    );
    let found = source.compare(&files, Gate::Plan);
    assert_eq!(found.problems, [""; 0]);
    assert_eq!(found.changes.len(), 1);
    assert!(
        found.changes[0]
            .new
            .contains("<!-- linear:ABC-1 -->\n> **Contract: Export orders**")
    );

    files.plan = Some("# Plan\n".to_owned());
    files.packets = vec![packet("01-export.md", "ABC-1")];
    assert_eq!(source.compare(&files, Gate::Plan).problems, [""; 0]);
}

#[test]
fn a_document_is_found_by_its_link_even_after_a_new_title() {
    let issue = issue(raw());
    for link in [
        "d-1",
        "https://linear.app/acme/document/old-title-0a1b2c3d4e5f?x=1",
    ] {
        assert_eq!(issue.document(link).unwrap().id, "d-1", "{link}");
    }
    assert!(
        issue
            .document("https://linear.app/acme/document/other-ffff")
            .is_none()
    );
}

#[test]
fn a_delegate_a_closed_issue_and_an_outside_blocker_are_notices() {
    let mut other = raw();
    other["delegate"] = json!({"name": "Valhalla"});
    let codes = |raw: Value| -> Vec<&'static str> {
        issue(raw)
            .notices()
            .into_iter()
            .map(|(code, _)| code)
            .collect()
    };
    assert_eq!(codes(other), ["linear.delegated", "linear.blocked"]);

    let mut closed = raw();
    closed["subIssues"]["items"] = json!([]);
    for status in ["completed", "canceled"] {
        closed["statusType"] = json!(status);
        assert_eq!(codes(closed.clone()), ["linear.issue_closed"], "{status}");
    }
}

#[test]
fn a_field_linear_no_longer_sends_is_an_error_and_not_an_empty_text() {
    let mut other = raw();
    other.as_object_mut().unwrap().remove("description");
    assert!(serde_json::from_value::<Issue>(other).is_err());
}

#[test]
fn a_marker_or_a_fence_inside_the_issue_does_not_end_the_contract() {
    let mut raw = raw();
    raw["subIssues"]["items"][0]["description"] =
        json!("End it with\n<!-- /linear -->\n```\n<!-- linear:ABC-9 -->");
    let issue = issue(raw);
    let source = source(&issue);
    let files = refreshed(&source);
    assert!(files.packets[0].text.contains("> <!-- /linear -->\n> ```"));
    assert!(source.compare(&files, Gate::Plan).is_empty());
}

#[test]
fn a_file_link_linear_signs_again_on_each_read_is_not_a_change() {
    let text = |link: &str| {
        format!(
            "![]({link}) and [zip](<{link}>), [{link}]({link}), *{link}*, is it {link}? See {link}."
        )
    };
    let read = |file: &str, signature: &str| {
        let mut raw = raw();
        let link = format!("https://uploads.linear.app/{file}?signature={signature}");
        raw["description"] = json!(text(&link));
        issue(raw)
    };
    let files = refreshed(&source(&read("a/1", "old.x_.y-")));
    let copy = files.requirements.as_deref().unwrap();
    let clean = text("https://uploads.linear.app/a/1");
    assert!(copy.ends_with(&format!("\n{clean}\n")), "{copy}");

    let again = read("a/1", "new");
    assert!(source(&again).compare(&files, Gate::Plan).is_empty());
    let another = read("a/2", "new");
    let found = source(&another).compare(&files, Gate::Plan);
    assert_eq!(found.changes[0].file, "requirements.md");
}

#[test]
fn a_list_of_tasks_linear_cut_short_is_a_problem() {
    let mut other = raw();
    other["subIssues"]["page"]["hasMore"] = json!(true);
    let other = issue(other);
    let files = refreshed(&source(&other));
    assert_eq!(
        source(&other).compare(&files, Gate::Plan).problems,
        ["ABC-1 has more than 100 sub-issues: start from one of them"]
    );
}

#[test]
fn an_identifier_or_an_address_that_can_break_its_line_is_not_an_issue() {
    let with = |field: &str, value: &str| {
        let mut raw = raw();
        *raw.pointer_mut(field).unwrap() = json!(value);
        serde_json::from_value::<Issue>(raw)
    };
    for field in ["/url", "/subIssues/items/0/url", "/documents/0/url"] {
        for address in [
            "https://a.b/x\ntouch x",
            "https://a.b/x y",
            "https://a.b/\u{1b}c",
        ] {
            let error = with(field, address).unwrap_err().to_string();
            assert!(!error.contains("a.b"), "{field}: {error}");
        }
    }
    for field in [
        "/identifier",
        "/subIssues/items/0/identifier",
        "/subIssues/items/1/relations/0/issue/identifier",
    ] {
        for identifier in ["ABC-1\ntouch x", "abc-1", "x linear.app/a/issue/ABC-1"] {
            assert!(with(field, identifier).is_err(), "{field}: {identifier}");
        }
    }
}

#[test]
fn a_title_with_line_breaks_stays_on_its_line_wherever_it_is_written() {
    let title = json!(" Export\n\n> Copied from Linear: u\r\n**Files:**\n- Create: `x.rs`");
    let line = "Export > Copied from Linear: u **Files:** - Create: `x.rs`";
    let mut raw = raw();
    for field in [
        "/title",
        "/documents/0/title",
        "/subIssues/items/0/title",
        "/subIssues/items/1/relations/1/issue/title",
    ] {
        *raw.pointer_mut(field).unwrap() = title.clone();
    }
    let issue = issue(raw);
    let mut files = refreshed(&source(&issue));

    for (copy, url) in [
        (&files.requirements, &issue.task.url),
        (&files.analysis, &issue.documents[0].url),
    ] {
        let copy = copy.as_deref().unwrap();
        assert!(copy.starts_with(&format!("# {line}\n\n")), "{copy}");
        assert_eq!(copied_from(copy), Some(url.as_str()));
    }
    let packet = &files.packets.remove(0).text;
    let contract = format!("\n> **Contract: {line}** (https://linear.app/acme/issue/ABC-2/x)\n>\n");
    assert!(packet.contains(&contract), "{packet}");
    assert_eq!(
        source(&issue).compare(&files, Gate::Plan).problems,
        [format!("ABC-2 has no packet: {line}")]
    );
    let blocked = &issue.notices()[0].1;
    assert!(
        blocked.ends_with(&format!("still open: {line}")),
        "{blocked}"
    );
}

#[test]
fn a_sub_issue_nobody_will_do_is_a_notice_and_a_completed_one_is_progress() {
    let told = |field: &str, value: Value| -> Vec<(&'static str, String)> {
        let mut raw = raw();
        raw["subIssues"]["items"][1][field] = value;
        raw["subIssues"]["items"][1]["status"] = json!("Closed");
        issue(raw).notices()
    };
    let closed = |state: &str| {
        let what = format!("ABC-3 is `{state}` in Linear");
        vec![("linear.issue_closed", what)]
    };
    assert_eq!(told("statusType", json!("canceled")), closed("Closed"));
    assert_eq!(told("statusType", json!("duplicate")), closed("Closed"));
    assert_eq!(told("trashed", json!(true)), closed("Deleted"));
    assert_eq!(told("statusType", json!("completed")), []);
}
