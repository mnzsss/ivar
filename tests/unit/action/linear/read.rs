#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use crate::action::linear::fake_linear::{FakeLinear, issue as raw};
use crate::action::linear::tests::hall;

#[test]
fn one_tool_call_reads_the_issue_with_its_documents_and_sub_issues() {
    let linear = FakeLinear::start(&raw("ABC-1", "Export orders", "Write a CSV."));
    let (_guard, layout) = hall(&linear);

    let read = issue(&layout, "ABC-1").unwrap();

    assert_eq!(read.task.title, "Export orders");
    let calls: Vec<Value> = linear
        .requests()
        .into_iter()
        .filter(|request| request["method"] == "tools/call")
        .collect();
    assert_eq!(calls.len(), 1);
    let arguments = &calls[0]["params"]["arguments"];
    assert_eq!(calls[0]["params"]["name"], "RetrieveEntities");
    assert_eq!(
        arguments["entities"][0],
        json!({ "type": "Issue", "id": "ABC-1" })
    );
    let asked = &arguments["selectByType"]["Issue"];
    assert_eq!(asked["documents"]["select"]["body"], true);
    assert_eq!(asked["subIssues"]["limit"], 100);
    assert_eq!(asked["subIssues"]["select"]["description"], true);
}

#[test]
fn each_way_of_not_reading_the_issue_has_its_own_code() {
    let linear = FakeLinear::start(&json!({}));
    let (_guard, layout) = hall(&linear);
    let code = || issue(&layout, "ABC-1").unwrap_err().code;

    assert_eq!(code(), "linear.unreadable", "an issue without its fields");
    let mut broken = raw("ABC-1", "Export orders", "Write a CSV.");
    broken["url"] = json!("https://linear.app/x\ntouch x");
    linear.set(&broken);
    assert_eq!(code(), "linear.unreadable", "an address of two lines");
    linear.answer(json!({ "structuredContent": { "entities": [] } }));
    assert_eq!(code(), "linear.issue_not_found");
    linear.answer(json!({ "isError": true, "content": [{ "text": "no such field" }] }));
    let failure = issue(&layout, "ABC-1").unwrap_err();
    assert_eq!(failure.code, "linear.unreadable");
    assert_eq!(failure.actual.as_deref(), Some("no such field"));
    linear.fail(Some(401));
    assert_eq!(code(), "linear.not_signed_in");
    linear.fail(Some(500));
    assert_eq!(code(), "linear.unreachable");
}

#[test]
fn the_server_is_the_one_named_linear_or_the_only_one_at_its_address() {
    let server_at = |name: &str, url: &str| McpServerDef {
        url: Some(url.to_owned()),
        ..serde_json::from_value(json!({ "name": name, "type": "http" })).unwrap()
    };
    let pick = |servers: &[McpServerDef]| {
        server(servers)
            .map(|server| server.name.clone())
            .map_err(|failure| failure.code)
    };
    let work = server_at("work", "https://mcp.linear.app/mcp");
    let home = server_at("home", "https://mcp.linear.app/mcp");

    assert_eq!(pick(&[]), Err("linear.no_server"));
    assert_eq!(pick(std::slice::from_ref(&work)), Ok("work".to_owned()));
    assert_eq!(pick(&[work.clone(), home]), Err("linear.no_server"));
    let named = server_at("linear", "http://127.0.0.1:9/mcp");
    assert_eq!(pick(&[work, named]), Ok("linear".to_owned()));
}
