#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use serde_json::{Value, json};

use super::*;

fn answer(text: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": 1, "result": { "content": [{ "type": "text", "text": text }] } })
}

fn failure(text: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": 1, "result": {
        "content": [{ "type": "text", "text": text }], "isError": true } })
}

fn text(response: &Value, block: usize) -> &str {
    response["result"]["content"][block]["text"]
        .as_str()
        .unwrap()
}

fn meta(response: &Value) -> &Value {
    &response["result"]["_meta"][META_KEY]
}

fn lines(count: usize) -> String {
    (0..count).map(|n| format!("line {n:04}\n")).collect()
}

fn items(count: usize) -> Value {
    let rows: Vec<Value> = (0..count)
        .map(|n| json!({ "id": n, "name": format!("item-{n}"), "body": "x".repeat(40) }))
        .collect();
    json!({ "items": rows, "evidence": "kept", "error": "also kept" })
}

#[test]
fn a_small_answer_passes_whole_and_reports_its_size() {
    let out = apply("memory_query", &json!({}), true, answer("short")).unwrap();
    assert_eq!(text(&out, 0), "short");
    assert_eq!(out["result"]["content"].as_array().unwrap().len(), 1);
    assert_eq!(meta(&out)["bytes"], 5);
    assert_eq!(meta(&out)["truncated"], false);
    assert_eq!(meta(&out)["next_cursor"], Value::Null);
}

#[test]
fn a_text_answer_is_cut_at_a_line_and_the_cursor_walks_the_rest() {
    let full = lines(500);
    let args = json!({ "max_bytes": 1000 });
    let mut joined = String::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0;
    loop {
        let mut call = args.clone();
        if let Some(cursor) = &cursor {
            call["cursor"] = json!(cursor);
        }
        let out = apply("get_callers", &call, true, answer(&full)).unwrap();
        assert!(text(&out, 0).len() <= 1000);
        assert!(text(&out, 0).ends_with('\n'), "cut at a line break");
        assert_eq!(meta(&out)["bytes"], full.len());
        joined.push_str(text(&out, 0));
        pages += 1;
        match meta(&out)["next_cursor"].as_str() {
            Some(next) => {
                assert_eq!(meta(&out)["truncated"], true);
                let notice = text(&out, 1);
                assert!(notice.contains(next), "{notice}");
                assert!(notice.contains("Repeat the same call"), "{notice}");
                cursor = Some(next.to_owned());
            }
            None => {
                assert_eq!(out["result"]["content"].as_array().unwrap().len(), 1);
                break;
            }
        }
    }
    assert!(pages > 1);
    assert_eq!(joined, full);
}

#[test]
fn a_json_answer_is_cut_by_whole_items_and_stays_valid() {
    let doc = items(200);
    let full = serde_json::to_string_pretty(&doc).unwrap();
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut call = json!({ "max_bytes": 2000 });
        if let Some(cursor) = &cursor {
            call["cursor"] = json!(cursor);
        }
        let out = apply("memory_query", &call, true, answer(&full)).unwrap();
        let page: Value = serde_json::from_str(text(&out, 0)).expect("a cut JSON answer parses");
        assert!(text(&out, 0).len() <= 2000);
        assert_eq!(page["evidence"], "kept");
        assert_eq!(page["error"], "also kept");
        seen.extend(page["items"].as_array().unwrap().iter().cloned());
        match meta(&out)["next_cursor"].as_str() {
            Some(next) => {
                assert!(next.starts_with('i'));
                assert!(text(&out, 1).contains("items omitted"), "{}", text(&out, 1));
                cursor = Some(next.to_owned());
            }
            None => break,
        }
    }
    assert_eq!(seen, doc["items"].as_array().unwrap().clone());
}

#[test]
fn fields_keep_the_named_keys_and_always_keep_errors_and_evidence() {
    let full = serde_json::to_string(&items(3)).unwrap();
    let out = apply(
        "memory_query",
        &json!({ "fields": ["name"] }),
        true,
        answer(&full),
    )
    .unwrap();
    let page: Value = serde_json::from_str(text(&out, 0)).unwrap();
    assert_eq!(page["items"][0], json!({ "name": "item-0" }));
    assert_eq!(page["evidence"], "kept");
    assert_eq!(page["error"], "also kept");
    assert_eq!(meta(&out)["fields"], json!(["name"]));
    assert!(text(&out, 0).len() < full.len());
}

#[test]
fn fields_on_a_top_level_array_project_each_item() {
    let full = json!([{ "a": 1, "b": 2 }, { "a": 3, "b": 4 }]).to_string();
    let out = apply(
        "get_dead_code",
        &json!({ "fields": ["b"] }),
        true,
        answer(&full),
    )
    .unwrap();
    assert_eq!(text(&out, 0), r#"[{"b":2},{"b":4}]"#);
}

#[test]
fn an_error_answer_is_never_cut_but_is_measured() {
    let message = format!("Error: {}", "boom ".repeat(1000));
    let out = apply(
        "get_callers",
        &json!({ "max_bytes": 1000 }),
        true,
        failure(&message),
    )
    .unwrap();
    assert_eq!(text(&out, 0), message);
    assert_eq!(out["result"]["isError"], true);
    assert_eq!(meta(&out)["bytes"], message.len());
    assert_eq!(meta(&out)["truncated"], false);
}

#[test]
fn a_tool_that_changes_state_is_measured_and_never_cut() {
    let big = lines(5000);
    let out = apply(
        "memory_write_page",
        &json!({ "max_bytes": 1000 }),
        false,
        answer(&big),
    )
    .unwrap();
    assert_eq!(text(&out, 0), big);
    assert_eq!(meta(&out)["bytes"], big.len());
    assert_eq!(meta(&out)["next_cursor"], Value::Null);
}

#[test]
fn a_tool_with_its_own_cursor_keeps_it_and_the_contract_reports_it() {
    let own = json!({ "sources": [1, 2], "truncated": true, "next_cursor": "src-9" }).to_string();
    let out = apply(
        "context_inspect",
        &json!({ "cursor": "src-1", "max_bytes": 1000 }),
        true,
        answer(&own),
    )
    .unwrap();
    assert_eq!(text(&out, 0), own);
    assert_eq!(meta(&out)["truncated"], true);
    assert_eq!(meta(&out)["next_cursor"], "src-9");
}

#[test]
fn an_oversized_item_falls_back_to_bytes_and_the_cursor_still_walks() {
    let doc = json!({ "items": [{ "body": "y".repeat(5000) }, { "body": "z" }] });
    let full = serde_json::to_string(&doc).unwrap();
    let mut joined = String::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut call = json!({ "max_bytes": 1000 });
        if let Some(cursor) = &cursor {
            call["cursor"] = json!(cursor);
        }
        let out = apply("memory_read_page", &call, true, answer(&full)).unwrap();
        assert!(text(&out, 0).len() <= 1000);
        joined.push_str(text(&out, 0));
        match meta(&out)["next_cursor"].as_str() {
            Some(next) => {
                assert!(next.starts_with('b'));
                cursor = Some(next.to_owned());
            }
            None => break,
        }
    }
    assert_eq!(joined, full);
}

#[test]
fn max_bytes_is_clamped_to_the_documented_range() {
    let full = lines(20_000);
    let low = apply(
        "get_callers",
        &json!({ "max_bytes": 1 }),
        true,
        answer(&full),
    )
    .unwrap();
    assert_eq!(meta(&low)["max_bytes"], MIN_MAX_BYTES);
    let high = apply(
        "get_callers",
        &json!({ "max_bytes": 10_000_000 }),
        true,
        answer(&full),
    )
    .unwrap();
    assert_eq!(meta(&high)["max_bytes"], HARD_MAX_BYTES);
    assert!(text(&high, 0).len() <= HARD_MAX_BYTES);
    let default = apply("get_callers", &json!({}), true, answer(&full)).unwrap();
    assert_eq!(meta(&default)["max_bytes"], DEFAULT_MAX_BYTES);
}

#[test]
fn malformed_arguments_and_foreign_cursors_are_refused() {
    let full = lines(500);
    for args in [
        json!({ "max_bytes": "big" }),
        json!({ "cursor": 3 }),
        json!({ "fields": "name" }),
        json!({ "fields": [1] }),
        json!({ "cursor": "zzz" }),
        json!({ "cursor": "b99999999" }),
        json!({ "cursor": "i3" }),
    ] {
        assert!(
            apply("get_callers", &args, true, answer(&full)).is_err(),
            "{args}"
        );
    }
}

#[test]
fn only_read_only_tools_outside_own_pagination_declare_the_arguments() {
    let mut read = json!({ "name": "get_callers", "annotations": { "readOnlyHint": true },
        "inputSchema": { "type": "object", "properties": {} } });
    declare(&mut read);
    for key in ["max_bytes", "cursor", "fields"] {
        assert!(read["inputSchema"]["properties"][key].is_object(), "{key}");
    }
    for tool in [
        json!({ "name": "memory_write_page", "annotations": { "readOnlyHint": false },
            "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "context_inspect", "annotations": { "readOnlyHint": true },
            "inputSchema": { "type": "object", "properties": {} } }),
    ] {
        let mut declared = tool.clone();
        declare(&mut declared);
        assert_eq!(declared, tool);
    }
}
