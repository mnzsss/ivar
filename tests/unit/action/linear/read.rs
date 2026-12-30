#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use crate::action::linear::fake_linear::{FakeLinear, issue as raw};
use crate::action::linear::tests::hall;
use crate::infra::oauth::AuthMode;
use crate::store::mcp_tokens::{self, McpToken};
use crate::test_support::FakeTelegram;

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
    let failure = issue(&layout, "ABC-1").unwrap_err();
    assert_eq!(failure.code, "linear.not_signed_in");
    // The refused token can still look valid here, and then only `--force`
    // opens the browser.
    let fix = &failure.fix_actions[0];
    let command = "ivar mcp auth linear --force";
    assert_eq!(fix.command.as_deref(), Some(command));
    assert!(fix.what.contains(command), "{}", fix.what);
    linear.fail(Some(500));
    assert_eq!(code(), "linear.unreachable");
    linear.fail(None);
    // JSON-RPC: a tool or an argument Linear no longer has, or its own fault.
    for (refusal, expected) in [
        (-32601, "linear.unreadable"),
        (-32602, "linear.unreadable"),
        (-32603, "linear.unreachable"),
    ] {
        linear.refuse(refusal);
        assert_eq!(code(), expected, "{refusal}");
    }
}

#[test]
fn an_expired_login_nobody_answered_to_renew_is_not_a_missing_login() {
    let linear = FakeLinear::start(&raw("ABC-1", "Export orders", "Write a CSV."));
    let (_guard, layout) = hall(&linear);
    let manifest = read_manifest(&layout).unwrap();
    let url = manifest.mcp_servers()[0].url.clone().unwrap();
    let code_with = |token_endpoint: String| {
        let token = McpToken {
            server_url: url.clone(),
            token_endpoint,
            resource: None,
            client_id: "cid".to_owned(),
            client_secret: None,
            auth_mode: AuthMode::None,
            access_token: "old".to_owned(),
            refresh_token: Some("again".to_owned()),
            expires_at: Some(0.0),
            account_label: None,
            login_id: None,
        };
        mcp_tokens::write(&layout, "linear", &token).unwrap();
        issue(&layout, "ABC-1").unwrap_err().code
    };
    // Bound and dropped, so nothing listens there.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/token", closed.local_addr().unwrap());
    drop(closed);
    assert_eq!(code_with(address), "linear.unreachable");
    let busy = FakeTelegram::start(vec![(503, "{}")]);
    assert_eq!(code_with(busy.api), "linear.unreachable");
    assert_eq!(linear.requests(), Vec::<Value>::new());

    // Refused, and only a new login helps.
    linear.fail(Some(401));
    let refused = FakeTelegram::start(vec![(400, "{}")]);
    assert_eq!(code_with(refused.api), "linear.not_signed_in");
}

#[test]
fn a_missing_login_names_one_command() {
    let linear = FakeLinear::start(&raw("ABC-1", "Export orders", "Write a CSV."));
    let (_guard, layout) = hall(&linear);
    let path = layout.root().join("ivar.json");
    let mut manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest["mcp"][0]["auth"] = json!("oauth");
    std::fs::write(&path, manifest.to_string()).unwrap();

    let failure = issue(&layout, "ABC-1").unwrap_err();

    assert_eq!(failure.code, "linear.not_signed_in");
    let actual = failure.actual.unwrap();
    assert!(!actual.contains("ivar mcp auth"), "{actual}");
    assert_eq!(linear.requests(), Vec::<Value>::new());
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
