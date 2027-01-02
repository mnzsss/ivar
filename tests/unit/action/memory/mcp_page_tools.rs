//! The definitions the page tools advertise, and `memory_read_page`.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::{Value, json};

use super::page_tests::page;
use crate::action::memory::mcp::{call, tool_definitions};
use crate::store::layout::Layout;
use crate::test_support::seeded_hall;

fn tool(name: &str) -> Value {
    tool_definitions()
        .into_iter()
        .find(|t| t["name"] == name)
        .unwrap()
}

#[test]
fn the_write_tool_describes_every_durable_kind_and_forbids_session() {
    let tool = tool("memory_write_page");
    let description = tool["description"].as_str().unwrap();

    let missing: Vec<&str> = [
        "product",
        "update",
        "decision",
        "gotcha",
        "procedure",
        "concept",
        "session",
    ]
    .into_iter()
    .filter(|kind| !description.contains(kind))
    .collect();

    assert_eq!(missing, Vec::<&str>::new());
    assert_eq!(tool["annotations"]["readOnlyHint"], false);
}

#[test]
fn the_write_tool_takes_null_preference_fields() {
    let tool = tool("memory_write_page");
    let properties = &tool["inputSchema"]["properties"];

    assert_eq!(properties["repos"]["type"], json!(["array", "null"]));
    assert_eq!(properties["required"]["type"], json!(["boolean", "null"]));
}

#[test]
fn the_patch_tool_takes_a_null_expiry() {
    assert_eq!(
        tool("memory_patch_page")["inputSchema"]["properties"]["expires_at"]["type"],
        json!(["string", "null"])
    );
}

#[test]
fn only_the_delete_tool_is_destructive() {
    let destructive: Vec<Value> = tool_definitions()
        .into_iter()
        .filter(|tool| tool["annotations"]["destructiveHint"] == true)
        .map(|tool| tool["name"].clone())
        .collect();

    assert_eq!(destructive, [json!("memory_delete_page")]);
}

#[test]
fn the_read_tools_are_read_only_and_review_tools_carry_no_hint() {
    let hints: Vec<(String, Value)> = tool_definitions()
        .into_iter()
        .map(|tool| {
            let name = tool["name"].as_str().unwrap().to_owned();
            (
                name,
                tool.get("annotations")
                    .map_or(Value::Null, |a| a["readOnlyHint"].clone()),
            )
        })
        .filter(|(_, hint)| *hint != json!(false))
        .collect();

    let expected: Vec<(String, Value)> = [
        "memory_query",
        "memory_status",
        "memory_read_page",
        "memory_recent",
        "memory_read_session_observations",
        "memory_lint",
        "memory_handoff_list",
        "memory_message_list",
    ]
    .into_iter()
    .map(|name| (name.to_owned(), json!(true)))
    .chain(
        ["memory_review", "memory_learning_review"]
            .into_iter()
            .map(|name| (name.to_owned(), Value::Null)),
    )
    .collect();
    let mut hints = hints;
    let mut expected = expected;
    hints.sort_by(|a, b| a.0.cmp(&b.0));
    expected.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(hints, expected);
}

#[test]
fn read_page_refuses_a_file_over_256_kib() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    page(
        &layout,
        "docs/memory/decision/huge.md",
        &format!("# Huge\n{}", "x".repeat(256 * 1024)),
    );

    let error = call(
        &layout,
        "memory_read_page",
        &json!({"path": "docs/memory/decision/huge.md"}),
    )
    .unwrap_err();

    assert_eq!(
        error,
        "`docs/memory/decision/huge.md` is larger than 256 KiB and was not read"
    );
}

#[cfg(unix)]
#[test]
fn read_page_refuses_a_fifo_without_blocking() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    std::fs::create_dir_all(root.join("docs/memory/decision")).unwrap();
    let fifo = root.join("docs/memory/decision/pipe.md");
    let made = std::process::Command::new("mkfifo")
        .arg(fifo.as_std_path())
        .status()
        .unwrap();
    assert!(made.success());

    let error = call(
        &layout,
        "memory_read_page",
        &json!({"path": "docs/memory/decision/pipe.md"}),
    )
    .unwrap_err();

    assert_eq!(
        error,
        "`docs/memory/decision/pipe.md` is not a regular file"
    );
}
