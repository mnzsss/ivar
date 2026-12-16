//! Unit tests for `crate::action::context::request_capture` and `calibrate`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::io::Write;

use camino::Utf8Path;
use serde_json::{Value, json};

use super::*;
use crate::action::Ctx;
use crate::action::context::calibrate::{self, summarise};
use crate::action::context::report::{self, ContextReport, ReportInput};
use crate::action::context::usage::Roots;
use crate::action::session::start::{self, StartInput};
use crate::test_support::{hall_root, seeded_hall};

const SECRET: &str = "SECRET-BODY-TEXT";

fn write_capture(
    layout: &Layout,
    id: &SessionId,
    seq: u32,
    provider: &str,
    complete: bool,
    body: Value,
    response: &str,
) {
    let envelope = json!({
        "meta": {"provider": provider, "complete": complete, "status": 200,
                 "ivar_session_id": id.as_str(), "method": "POST", "path": "/x",
                 "schema_version": 1, "upstream": "u", "header_names": []},
        "encoding": null, "decoded": true, "body": body, "body_text": null
    });
    let base = format!("20261213T000000.000Z-{seq:04}");
    for (ext, text) in [
        ("request.json", envelope.to_string()),
        ("response.txt", response.to_owned()),
    ] {
        captures::create_file(layout, id, &format!("{base}.{ext}"))
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }
}

fn write_tagged_capture(layout: &Layout, id: &SessionId, base: &str, request_id: Option<&str>) {
    let mut meta = json!({"provider": "anthropic", "complete": true, "status": 200,
                 "ivar_session_id": id.as_str(), "method": "POST", "path": "/v1/messages",
                 "schema_version": 1, "upstream": "u", "header_names": []});
    if let Some(request_id) = request_id {
        meta["response_request_id"] = json!(request_id);
    }
    let envelope = json!({
        "meta": meta, "encoding": null, "decoded": true,
        "body": {"model": "claude-sonnet-4-5", "messages": []}, "body_text": null
    });
    for (ext, text) in [
        ("request.json", envelope.to_string()),
        ("response.txt", anthropic_response(1, 0, 0)),
    ] {
        captures::create_file(layout, id, &format!("{base}.{ext}"))
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }
}

#[test]
fn a_native_session_gets_only_the_captures_of_its_own_requests() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let proxy = SessionId::new("0b6c9c1e-3b1f-4c9b-9d6e-1f2a3b4c5d6e").unwrap();
    write_tagged_capture(&layout, &proxy, "1-mine", Some("req_mine"));
    write_tagged_capture(&layout, &proxy, "2-other", Some("req_other"));
    write_tagged_capture(&layout, &proxy, "3-none", None);

    let ids: std::collections::BTreeSet<String> = ["req_mine".to_owned()].into();
    let section =
        super::section_for_requests(&super::RequestIndex::build(&layout), "native", &ids).unwrap();

    assert_eq!(section.requests.len(), 1);
    assert!(section.requests[0].capture.starts_with("1-mine"));
    assert!(
        super::section_for_requests(
            &super::RequestIndex::build(&layout),
            "native",
            &Default::default()
        )
        .is_none()
    );
}

fn anthropic_response(input: u64, read: u64, created: u64) -> String {
    format!(
        "event: message_start\ndata: {{\"type\":\"message_start\",\"message\":{{\"usage\":{{\"input_tokens\":{input},\"cache_read_input_tokens\":{read},\"cache_creation_input_tokens\":{created},\"output_tokens\":1}}}}}}\n\nevent: message_delta\ndata: {{\"type\":\"message_delta\",\"delta\":{{}},\"usage\":{{\"output_tokens\":20}}}}\n\n"
    )
}

fn codex_response(input: u64) -> String {
    format!(
        "event: response.completed\ndata: {{\"type\":\"response.completed\",\"response\":{{\"usage\":{{\"input_tokens\":{input},\"output_tokens\":4}}}}}}\n\n"
    )
}

fn claude_body(tools: Value) -> Value {
    json!({
        "model": "claude-sonnet-5-5",
        "system": [{"type": "text", "text": SECRET}],
        "messages": [{"role": "user", "content": "hello"}],
        "tools": tools,
    })
}

fn report_for(root: &Utf8Path, id: &str) -> ContextReport {
    let (_g, base) = hall_root();
    let roots = Roots {
        claude_projects: Some(base.join("claude")),
        codex_sessions: Some(base.join("codex")),
        home: None,
    };
    let input = ReportInput {
        session: Some(id.to_owned()),
        list: false,
    };
    report::run_with(&Ctx::new(root.to_owned()), &input, &roots)
        .unwrap()
        .value
}

fn session_id() -> SessionId {
    SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap()
}

fn db_bytes(root: &Utf8Path) -> String {
    let mut stored = Vec::new();
    for file in ["memory.db", "memory.db-wal"] {
        stored.extend(std::fs::read(root.join(".ivar").join(file)).unwrap_or_default());
    }
    String::from_utf8_lossy(&stored).into_owned()
}

#[test]
fn reported_and_estimated_tokens_show_for_claude_code_and_codex() {
    let (_g, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let (claude, codex) = (session_id(), session_id());
    let full = json!([{"name": "Read", "input_schema": {"type": "object"}}]);
    let body = claude_body(full);
    let counted = tokenize::o200k_count(
        &json!({"messages": body["messages"], "system": body["system"], "tools": body["tools"]})
            .to_string(),
    );
    write_capture(
        &layout,
        &claude,
        0,
        "anthropic",
        true,
        body.clone(),
        &anthropic_response(counted - 5, 3, 2),
    );
    write_capture(
        &layout,
        &claude,
        1,
        "anthropic",
        true,
        body.clone(),
        &anthropic_response(900_000, 0, 0),
    );
    write_capture(
        &layout,
        &claude,
        2,
        "anthropic",
        false,
        body,
        &anthropic_response(5, 0, 0),
    );
    write_capture(
        &layout,
        &codex,
        0,
        "openai",
        true,
        json!({"model": "gpt-5-codex", "instructions": SECRET, "input": "hello", "tools": []}),
        &codex_response(700),
    );

    let found = report_for(&root, claude.as_str());
    let [section] = found.captured.as_slice() else {
        panic!("one captured section");
    };
    assert!(section.approximate);
    let [first, second, incomplete] = section.requests.as_slice() else {
        panic!("three requests");
    };
    assert_eq!(first.reported.0, Some(counted));
    assert_eq!(first.estimated.0.unwrap().min, counted);
    assert_eq!(first.within_estimate, Within::Inside);
    assert_eq!(second.within_estimate, Within::Outside);
    // An incomplete capture reports unknown, never 0.
    assert_eq!(incomplete.reported.0, None);
    assert_eq!(incomplete.within_estimate, Within::Unknown);
    let json = serde_json::to_value(&found).unwrap();
    assert_eq!(json["captured"][0]["requests"][2]["reported"], "unknown");

    let found = report_for(&root, codex.as_str());
    let request = &found.captured[0].requests[0];
    assert_eq!(request.reported.0, Some(700));
    assert!(request.estimated.0.is_some());
    assert!(found.sessions.is_empty());

    // Nothing from a capture reaches memory.db, and only numbers print.
    assert!(!db_bytes(&root).contains(SECRET));
    let mut text = Vec::new();
    found.write_human(&mut text).unwrap();
    assert!(!String::from_utf8(text).unwrap().contains(SECRET));
}

#[test]
fn a_body_that_was_not_decoded_or_an_unknown_model_has_no_estimate() {
    let (_g, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let id = session_id();
    write_capture(
        &layout,
        &id,
        0,
        "anthropic",
        true,
        Value::Null,
        &anthropic_response(10, 0, 0),
    );
    write_capture(
        &layout,
        &id,
        1,
        "anthropic",
        true,
        json!({"model": "some-local-model", "messages": []}),
        &anthropic_response(10, 0, 0),
    );
    write_capture(
        &layout,
        &id,
        2,
        "anthropic",
        true,
        claude_body(json!([])),
        "garbage",
    );

    let found = report_for(&root, id.as_str());
    let requests = &found.captured[0].requests;
    assert_eq!(requests[0].estimated.0, None);
    assert_eq!(requests[0].reported.0, Some(10));
    assert_eq!(requests[1].estimated.0, None);
    // A malformed usage is unknown, not zero.
    assert_eq!(requests[2].reported.0, None);
}

#[test]
fn schemas_are_deferred_only_with_a_tool_search_tool_and_fewer_full_schemas() {
    let (_g, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let id = session_id();
    let schema = json!({"type": "object"});
    let deferred = json!([
        {"name": "ToolSearch", "input_schema": schema},
        {"name": "mcp__x__a", "defer_loading": true, "input_schema": schema},
        {"name": "mcp__x__b"},
    ]);
    let inlined = json!([
        {"name": "Read", "input_schema": schema},
        {"name": "Edit", "input_schema": schema},
    ]);
    write_capture(
        &layout,
        &id,
        0,
        "anthropic",
        true,
        claude_body(deferred),
        &anthropic_response(1, 0, 0),
    );
    write_capture(
        &layout,
        &id,
        1,
        "anthropic",
        true,
        claude_body(inlined),
        &anthropic_response(1, 0, 0),
    );

    let found = report_for(&root, id.as_str());
    let [a, b] = found.captured[0].requests.as_slice() else {
        panic!("two requests");
    };
    assert_eq!(
        (a.schemas, a.tools_with_schema, a.tools, a.tool_search),
        (Schemas::Deferred, 1, 3, true)
    );
    assert_eq!(b.schemas, Schemas::NotDeferred);
    assert!(!b.tool_search);
}

fn profile_hall(profiles: &Value) -> (tempfile::TempDir, Utf8PathBufAlias) {
    let (guard, root) = seeded_hall();
    let path = root.join("ivar.json");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    doc["mcp"] = json!([{"name": "docs", "type": "http", "url": "https://example.com/mcp"}]);
    doc["context"] = json!({ "profiles": profiles });
    std::fs::write(&path, doc.to_string()).unwrap();
    (guard, root)
}

type Utf8PathBufAlias = camino::Utf8PathBuf;

fn start_under(root: &Utf8Path, profile: &str) -> String {
    start::start(
        &Ctx::new(root.to_owned()),
        StartInput {
            feature: None,
            resume: false,
            provider: None,
            detached: true,
            relay: false,
            prompt: None,
            profile: Some(profile.to_owned()),
            capture: false,
        },
    )
    .unwrap()
    .value
    .session_id
}

fn denied_capture(layout: &Layout, id: &SessionId) {
    let schema = json!({"type": "object"});
    let tools = json!([
        {"name": "mcp__acme-docs__drop", "input_schema": schema},
        {"name": "mcp__acme-docs__read", "input_schema": schema},
    ]);
    write_capture(
        layout,
        id,
        0,
        "anthropic",
        true,
        claude_body(tools),
        &anthropic_response(1, 0, 0),
    );
}

#[test]
fn a_tool_the_profile_denies_but_the_capture_has_is_a_finding() {
    let (_g, root) = profile_hall(&json!({"lean": {"mcp": {"docs": {"deny": ["drop"]}}}}));
    let layout = Layout::at(root.clone());
    let session = start_under(&root, "lean");
    let id = SessionId::new(session.clone()).unwrap();
    denied_capture(&layout, &id);

    let found = report_for(&root, &session);
    let section = &found.captured[0];
    assert_eq!(section.denied_tools.status, "checked");
    let [finding] = section.findings.as_slice() else {
        panic!("one finding");
    };
    assert_eq!(finding.code, DENIED_TOOL);
    assert_eq!(finding.severity, Severity::Warning);
    assert_eq!(finding.subject, "mcp__acme-docs__drop");
    let evidence = finding.evidence.as_ref().unwrap();
    assert!(evidence.ids.iter().any(|i| i.ends_with(".request.json")));

    // Once the view dir is gone, the snapshot's hash still names the profile.
    std::fs::remove_dir_all(layout.discovery_session(&id)).unwrap();
    let found = report_for(&root, &session);
    assert_eq!(found.captured[0].findings.len(), 1);

    // A profile that changed since the start is never guessed.
    let path = root.join("ivar.json");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    doc["context"] = json!({"profiles": {"lean": {"mcp": {"docs": {"deny": ["read"]}}}}});
    std::fs::write(&path, doc.to_string()).unwrap();
    let found = report_for(&root, &session);
    assert_eq!(found.captured[0].denied_tools.status, PROFILE_CHANGED);
    assert!(found.captured[0].findings.is_empty());
}

fn sample(reported: u64) -> Calibration {
    Calibration {
        family: "anthropic",
        reported,
        o200k: 1000,
        current: Range {
            min: 1000,
            max: 1300,
        },
    }
}

#[test]
fn calibrate_follows_steps_four_to_six_of_the_guide() {
    let mut samples: Vec<Calibration> = (0..20).map(|i| sample(1000 + i * 10)).collect();
    samples.push(sample(1400));
    let family = summarise("anthropic", &samples, 3);
    assert_eq!((family.samples, family.excluded), (21, 3));
    // Nearest rank: the 2nd of 21 is 1.01, the 20th is 1.19.
    assert_eq!((family.p5, family.p95), (Some(1.01), Some(1.19)));
    // 1.4 is outside 1.00-1.30, and inside 1.01 x 0.8 to 1.19 x 1.2 = 1.428.
    assert_eq!(family.current_range_coverage, Some(0.9524));
    assert_eq!(family.candidate_range_coverage, Some(1.0));
}

#[test]
fn calibrate_prints_numbers_only_and_writes_nothing() {
    let (_g, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let ctx = Ctx::new(root.clone());
    let none = calibrate::run(&ctx).unwrap().value;
    let mut text = Vec::new();
    none.write_human(&mut text).unwrap();
    assert_eq!(String::from_utf8(text).unwrap(), "no samples\n");

    let id = session_id();
    let body = claude_body(json!([]));
    let counted = tokenize::o200k_count(
        &json!({"messages": body["messages"], "system": body["system"], "tools": body["tools"]})
            .to_string(),
    );
    write_capture(
        &layout,
        &id,
        0,
        "anthropic",
        true,
        body.clone(),
        &anthropic_response(counted, 0, 0),
    );
    write_capture(
        &layout,
        &id,
        1,
        "anthropic",
        false,
        body,
        &anthropic_response(counted, 0, 0),
    );
    write_capture(
        &layout,
        &id,
        2,
        "anthropic",
        true,
        Value::Null,
        &anthropic_response(5, 0, 0),
    );
    let before = db_bytes(&root);

    let found = calibrate::run(&ctx).unwrap().value;
    let [family] = found.families.as_slice() else {
        panic!("one family");
    };
    assert_eq!(
        (family.family.as_str(), family.samples, family.excluded),
        ("anthropic", 1, 2)
    );
    assert_eq!(family.p5, Some(1.0));
    assert_eq!(family.current_range_coverage, Some(1.0));
    let mut text = Vec::new();
    found.write_human(&mut text).unwrap();
    let text = String::from_utf8(text).unwrap();
    assert!(!text.contains(SECRET) && text.contains("anthropic"));
    assert!(!serde_json::to_string(&found).unwrap().contains(SECRET));
    assert_eq!(db_bytes(&root), before);
}

#[test]
fn a_capture_is_split_into_system_tool_schema_and_hook_classes() {
    let reminder = "<system-reminder>\nSessionStart:startup hook success: HOOK-OUTPUT-TEXT\n</system-reminder>";
    let envelope = json!({
        "meta": {"provider": "anthropic", "complete": false, "status": 200},
        "body": {
            "model": "claude-sonnet-5-5",
            "system": [{"type": "text", "text": "You are a harness. ".repeat(40)}],
            "tools": [
                {"name": "Bash", "input_schema": {"type": "object", "properties": {"command": {"type": "string"}}}},
                {"name": "mcp__hall__search", "input_schema": {"type": "object", "properties": {"q": {"type": "string"}}}}
            ],
            "messages": [
                {"role": "user", "content": [
                    {"type": "text", "text": reminder},
                    {"type": "text", "text": "<system-reminder>\nplain reminder\n</system-reminder>"},
                    {"type": "text", "text": "hello"}
                ]}
            ]
        }
    });

    let sample = parse("0001", &envelope, None);

    let c = sample.classes;
    for class in [
        c.system,
        c.native_tool_schema,
        c.mcp_tool_schema,
        c.hook_output,
    ] {
        assert!(class.0.is_some_and(|r| r.max > 0), "{c:?}");
    }
    let hook = c.hook_output.0.unwrap();
    let total = tokenize::estimate("claude-sonnet-5-5", reminder);
    assert!(
        hook.max <= total.max + 8,
        "only the hook reminder counts: {hook:?}"
    );
    assert!(is_hook_reminder(reminder));
    assert!(!is_hook_reminder(
        "<system-reminder>\nplain reminder\n</system-reminder>"
    ));
}
