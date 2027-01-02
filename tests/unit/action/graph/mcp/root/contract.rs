//! The output contract of `action::mcp::output`, tool by tool through the server.

use super::*;
use crate::action::mcp::groups::ToolGroup;

fn call(
    db: &GraphDb,
    root: &std::path::Path,
    name: &str,
    arguments: &Value,
    groups: Option<&[ToolGroup]>,
) -> Value {
    let cwd = camino::Utf8PathBuf::from_path_buf(root.to_path_buf()).unwrap();
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": name, "arguments": arguments }});
    handle_json_rpc_as(
        db,
        Workdir {
            hall_root: Some(root),
            cwd: &cwd,
        },
        Surface {
            tools: ToolSurface::All,
            groups,
        },
        &request,
        &mut |_| Ok(json!({"status": "ok"})),
        None,
        None,
    )
    .expect("response")
}

fn blocks(response: &Value) -> Vec<&str> {
    response["result"]["content"]
        .as_array()
        .unwrap()
        .iter()
        .map(|block| block["text"].as_str().unwrap())
        .collect()
}

fn meta(response: &Value) -> &Value {
    &response["result"]["_meta"]["ivar/output"]
}

/// Every key of the contract is present, and truncation, cursor and notice agree.
fn assert_contract(tool: &str, response: &Value) {
    let meta = meta(response);
    assert!(meta["bytes"].is_u64(), "{tool}: {response}");
    assert!(meta["returned_bytes"].is_u64(), "{tool}: {response}");
    let truncated = meta["truncated"]
        .as_bool()
        .unwrap_or_else(|| panic!("{tool}: {response}"));
    assert!(meta.get("next_cursor").is_some(), "{tool}: {response}");
    if truncated && !crate::action::mcp::output::owns_pagination(tool) {
        let cursor = meta["next_cursor"].as_str().unwrap();
        let notice = blocks(response)[1];
        assert!(notice.contains(cursor), "{tool}: {notice}");
        assert!(notice.contains("Repeat the same call"), "{tool}: {notice}");
    }
}

fn graph_calls() -> Vec<(&'static str, Value)> {
    vec![
        ("graph_explore", json!({"query": "fanout_root"})),
        ("get_callers", json!({"symbol": "fanout_root"})),
        ("get_callees", json!({"symbol": "caller_001"})),
        (
            "get_file_outline",
            json!({"file": "src/fanout.rs", "repo": "my-repo"}),
        ),
        ("get_affected_tests", json!({"files": ["src/fanout.rs"]})),
        (
            "get_path",
            json!({"from": "caller_001", "to": "fanout_root"}),
        ),
        ("get_impact", json!({"symbol": "fanout_root"})),
        ("refresh_index", json!({})),
        ("get_dead_code", json!({})),
        ("get_complexity", json!({})),
        ("get_hierarchy", json!({"symbol": "fanout_root"})),
        ("graph_feedback", json!({"query": "q", "reason": "r"})),
    ]
}

#[test]
fn every_graph_tool_reports_size_truncation_and_cursor() {
    let (db, temp) = fanout_fixture();
    for (tool, args) in graph_calls() {
        let response = call(&db, temp.path(), tool, &args, None);
        assert_contract(tool, &response);
        let small = call(
            &db,
            temp.path(),
            tool,
            &merge(&args, json!({"max_bytes": 1000})),
            None,
        );
        assert_contract(tool, &small);
        assert!(
            blocks(&small)[0].len() <= 1000 || tool == "refresh_index",
            "{tool}"
        );
    }
}

fn merge(args: &Value, extra: Value) -> Value {
    let mut merged = args.clone();
    for (key, value) in extra.as_object().unwrap() {
        merged[key] = value.clone();
    }
    merged
}

fn walk(db: &GraphDb, root: &std::path::Path, tool: &str, args: &Value) -> (Vec<String>, usize) {
    let mut pages = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut call_args = args.clone();
        if let Some(cursor) = &cursor {
            call_args["cursor"] = json!(cursor);
        }
        let response = call(db, root, tool, &call_args, None);
        assert_contract(tool, &response);
        assert_eq!(
            response["result"]["isError"],
            Value::Null,
            "{tool}: {response}"
        );
        pages.push(blocks(&response)[0].to_owned());
        match meta(&response)["next_cursor"].as_str() {
            Some(next) => cursor = Some(next.to_owned()),
            None => return (pages, meta(&response)["bytes"].as_u64().unwrap() as usize),
        }
    }
}

#[test]
fn a_big_markdown_answer_is_cut_and_the_cursor_returns_all_of_it() {
    let (db, temp) = fanout_fixture();
    for (tool, args) in [
        ("get_callers", json!({"symbol": "fanout_root"})),
        ("get_impact", json!({"symbol": "fanout_root"})),
        ("graph_explore", json!({"query": "fanout_root"})),
    ] {
        let (small, total) = walk(
            &db,
            temp.path(),
            tool,
            &merge(&args, json!({"max_bytes": 1000})),
        );
        // The tools already bound their own answers; only the two that exceed the smallest
        // `max_bytes` must come back in pages.
        assert!(
            small.len() > 1 || tool == "graph_explore",
            "{tool}: {total} bytes in one page"
        );
        assert!(small.iter().all(|page| page.len() <= 1000), "{tool}");
        let (large, same_total) = walk(
            &db,
            temp.path(),
            tool,
            &merge(&args, json!({"max_bytes": 48000})),
        );
        assert_eq!(total, same_total, "{tool}");
        assert_eq!(small.concat(), large.concat(), "{tool}");
    }
}

#[test]
fn a_big_json_answer_is_cut_into_valid_pages_and_fields_project_them() {
    let (db, temp) = fanout_fixture();
    let args = json!({"symbol": "fanout_root", "format": "json", "max_bytes": 3000});
    let first = call(&db, temp.path(), "get_callers", &args, None);
    assert_eq!(meta(&first)["truncated"], true, "{first}");
    let page: Value = serde_json::from_str(blocks(&first)[0]).expect("a cut JSON answer parses");
    assert!(!page.as_array().unwrap().is_empty());

    let key = page[0].as_object().unwrap().keys().next().unwrap().clone();
    let projected = call(
        &db,
        temp.path(),
        "get_callers",
        &merge(&args, json!({"fields": [key]})),
        None,
    );
    let slim: Value = serde_json::from_str(blocks(&projected)[0]).unwrap();
    assert_eq!(slim[0].as_object().unwrap().len(), 1);
    assert!(meta(&projected)["bytes"].as_u64() < meta(&first)["bytes"].as_u64());
}

#[test]
fn a_graph_error_is_kept_whole_and_still_measured() {
    let (db, temp) = fanout_fixture();
    let cwd = camino::Utf8PathBuf::from_path_buf(temp.path().to_path_buf()).unwrap();
    for max_bytes in [None, Some(1000)] {
        let mut arguments = json!({"query": "fanout_root"});
        if let Some(max_bytes) = max_bytes {
            arguments["max_bytes"] = json!(max_bytes);
        }
        let request = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "graph_explore", "arguments": arguments }});
        // No hall root: `graph_explore` answers with an error.
        let response = handle_json_rpc_as(
            &db,
            Workdir {
                hall_root: None,
                cwd: &cwd,
            },
            Surface::default(),
            &request,
            &mut |_| Ok(json!({"status": "ok"})),
            None,
            None,
        )
        .unwrap();
        assert_eq!(response["result"]["isError"], true, "{response}");
        assert_eq!(
            blocks(&response),
            ["Error: Hall root is required for explore snippet reading"]
        );
        assert_eq!(meta(&response)["truncated"], false);
        assert!(meta(&response)["bytes"].as_u64().unwrap() > 0);
    }
}

#[test]
fn bad_contract_arguments_are_a_tool_error_naming_the_argument() {
    let (db, temp) = fanout_fixture();
    for (args, needle) in [
        (
            json!({"symbol": "fanout_root", "max_bytes": "x"}),
            "`max_bytes`",
        ),
        (json!({"symbol": "fanout_root", "fields": 3}), "`fields`"),
        (
            json!({"symbol": "fanout_root", "cursor": "nope"}),
            "`cursor`",
        ),
    ] {
        let response = call(&db, temp.path(), "get_callers", &args, None);
        assert_eq!(response["result"]["isError"], true, "{response}");
        assert!(blocks(&response)[0].contains(needle), "{response}");
    }
}

fn memory_calls(root: &camino::Utf8Path) -> Vec<(&'static str, Value)> {
    let _ = root;
    vec![
        ("memory_query", json!({"query": "teardown"})),
        ("memory_status", json!({})),
        (
            "memory_read_page",
            json!({"path": "docs/memory/gotcha/a.md"}),
        ),
        ("memory_recent", json!({})),
        ("memory_read_session_observations", json!({"session": "s1"})),
        ("memory_lint", json!({})),
        ("memory_review", json!({})),
        (
            "memory_learning_review",
            json!({
                "operation": "lookup",
                "snapshot_id": "a".repeat(64),
                "review_scope": "hall",
                "target": "docs/memory/gotcha/a.md"
            }),
        ),
        (
            "memory_write_page",
            json!({"kind": "gotcha", "title": "Written", "body": "b"}),
        ),
        (
            "memory_patch_page",
            json!({"path": "docs/memory/gotcha/written.md", "old": "b", "new": "c"}),
        ),
        (
            "memory_delete_page",
            json!({"path": "docs/memory/gotcha/written.md"}),
        ),
        ("memory_handoff_begin", json!({"summary": "s"})),
        ("memory_handoff_list", json!({})),
        ("memory_handoff_accept", json!({})),
        ("memory_handoff_cancel", json!({"handoff_id": "none"})),
        (
            "memory_message_send",
            json!({"to": {"provider": "claude"}, "body": "hi"}),
        ),
        ("memory_message_list", json!({})),
        ("memory_message_pop", json!({})),
        ("memory_message_cancel", json!({"message_id": "none"})),
        ("context_inspect", json!({})),
        (
            "context_suggest",
            json!({"feature": "suggest", "task": "01-task"}),
        ),
    ]
}

fn memory_hall() -> (tempfile::TempDir, camino::Utf8PathBuf) {
    let (guard, root) = crate::test_support::seeded_hall();
    std::fs::create_dir_all(root.join("docs/memory/gotcha")).unwrap();
    std::fs::write(
        root.join("docs/memory/gotcha/a.md"),
        "# A\nabout teardown\n",
    )
    .unwrap();
    use crate::domain::feature::Feature;
    use crate::domain::name::{BranchName, FeatureName};
    use crate::store::layout::Layout;
    let layout = Layout::at(root.clone());
    let name = FeatureName::new("suggest").unwrap();
    Feature::new(name.clone(), BranchName::new("suggest").unwrap())
        .write(&layout)
        .unwrap();
    let tasks = layout.plan_dir(&name).join("tasks");
    std::fs::create_dir_all(&tasks).unwrap();
    std::fs::write(
        tasks.join("01-task.md"),
        "**Files:**\n- Create: `src/new.rs`\n",
    )
    .unwrap();
    (guard, root)
}

#[test]
fn every_memory_and_context_tool_reports_size_truncation_and_cursor() {
    let (_guard, root) = memory_hall();
    let db = GraphDb::open_in_memory().unwrap();
    let calls = memory_calls(&root);
    for tool in list_tools(ToolSurface::All).as_array().unwrap() {
        let name = tool["name"].as_str().unwrap();
        if ToolGroup::of(name) == Some(ToolGroup::Graph) {
            continue;
        }
        let (_, args) = calls
            .iter()
            .find(|(candidate, _)| *candidate == name)
            .unwrap_or_else(|| panic!("{name} has no contract test: add it to memory_calls"));
        let response = call(&db, root.as_std_path(), name, args, None);
        assert_contract(name, &response);
    }
}

#[test]
fn context_suggestions_accept_output_projection_and_continuation() {
    use std::fmt::Write as _;

    let (_guard, root) = memory_hall();
    let db = GraphDb::open_in_memory().unwrap();
    let mut task = String::from("**Files:**\n");
    for index in 0..40 {
        writeln!(task, "- Create: `missing:src/file_{index:02}.rs`").unwrap();
    }
    std::fs::write(root.join(".ivar/features/suggest/tasks/01-task.md"), task).unwrap();
    let args = json!({
        "feature": "suggest", "task": "01-task", "max_bytes": 1000,
        "fields": ["task", "reason"],
    });
    let tool = "context_suggest";
    let (pages, _) = walk(&db, root.as_std_path(), tool, &args);
    assert!(pages.len() > 1);
    let mut reasons = Vec::new();
    for page in pages {
        assert!(page.len() <= 1000);
        let page: Value = serde_json::from_str(&page).unwrap();
        assert_eq!(page["task"], "01-task.md");
        assert!(page.get("feature").is_none());
        reasons.extend(page["notes"].as_array().unwrap().iter().cloned());
    }
    for index in 0..40 {
        let reason = format!("No checkout resolves missing:src/file_{index:02}.rs");
        assert_eq!(
            reasons
                .iter()
                .filter(|note| note["reason"] == reason)
                .count(),
            1
        );
    }
}

#[test]
fn a_big_memory_page_is_cut_and_the_cursor_returns_all_of_it() {
    let (_guard, root) = memory_hall();
    let db = GraphDb::open_in_memory().unwrap();
    let body: String = (0..600)
        .map(|n| format!("Remember point {n:04}.\n"))
        .collect();
    std::fs::write(
        root.join("docs/memory/gotcha/big.md"),
        format!("---\ntitle: Big\n---\n{body}"),
    )
    .unwrap();
    let args = json!({"path": "docs/memory/gotcha/big.md", "max_bytes": 2000});
    let (small, total) = walk(&db, root.as_std_path(), "memory_read_page", &args);
    assert!(small.len() > 1, "{total} bytes");
    let (large, _) = walk(
        &db,
        root.as_std_path(),
        "memory_read_page",
        &json!({"path": "docs/memory/gotcha/big.md", "max_bytes": 48000}),
    );
    assert_eq!(small.concat(), large.concat());
}

#[test]
fn a_memory_error_is_kept_whole_and_a_write_is_never_cut() {
    let (_guard, root) = memory_hall();
    let db = GraphDb::open_in_memory().unwrap();
    let missing = call(
        &db,
        root.as_std_path(),
        "memory_read_page",
        &json!({"path": "docs/memory/gotcha/none.md", "max_bytes": 1000}),
        None,
    );
    assert_eq!(missing["result"]["isError"], true, "{missing}");
    assert_eq!(meta(&missing)["truncated"], false);

    let long_title = "w".repeat(3000);
    let written = call(
        &db,
        root.as_std_path(),
        "memory_write_page",
        &json!({"kind": "gotcha", "title": "Big write", "body": long_title, "max_bytes": 1000}),
        None,
    );
    assert_contract("memory_write_page", &written);
    assert_eq!(meta(&written)["truncated"], false, "{written}");
}

#[test]
fn the_declared_arguments_sit_on_every_read_only_tool_but_not_on_the_others() {
    for tool in list_tools(ToolSurface::All).as_array().unwrap() {
        let name = tool["name"].as_str().unwrap();
        let properties = &tool["inputSchema"]["properties"];
        let declared = properties.get("max_bytes").is_some();
        let expected = tool["annotations"]["readOnlyHint"] == true
            && !crate::action::mcp::output::owns_pagination(name);
        assert_eq!(declared, expected, "{name}");
        if declared {
            assert!(properties.get("cursor").is_some() && properties.get("fields").is_some());
        }
    }
}

#[test]
fn groups_narrow_the_listed_tools_and_refuse_the_others() {
    let (db, temp) = fanout_fixture();
    let names = |groups: &[ToolGroup]| -> Vec<String> {
        list_tools_in(ToolSurface::All, Some(groups))
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        names(&[ToolGroup::Context]),
        ["context_inspect", "context_suggest"]
    );
    assert_eq!(names(&[ToolGroup::Graph]).len(), 12);
    let memory = names(&[
        ToolGroup::MemoryRead,
        ToolGroup::MemoryWrite,
        ToolGroup::Handoff,
    ]);
    assert_eq!(memory.len(), 19);
    assert!(memory.iter().all(|name| name.starts_with("memory_")));
    assert_eq!(
        list_tools_in(ToolSurface::All, None),
        list_tools(ToolSurface::All)
    );

    let only_memory = [ToolGroup::MemoryRead];
    let refused = call(
        &db,
        temp.path(),
        "get_callers",
        &json!({"symbol": "fanout_root"}),
        Some(&only_memory),
    );
    assert_eq!(refused["result"]["isError"], true, "{refused}");
    assert!(
        blocks(&refused)[0].contains("`graph` tool group"),
        "{refused}"
    );
    let listed = handle_json_rpc_as(
        &db,
        Workdir {
            hall_root: Some(temp.path()),
            cwd: &camino::Utf8PathBuf::from_path_buf(temp.path().to_path_buf()).unwrap(),
        },
        Surface {
            tools: ToolSurface::Explore,
            groups: Some(&[ToolGroup::Graph]),
        },
        &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
        &mut |_| Ok(json!({})),
        None,
        None,
    )
    .unwrap();
    let listed: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(listed, ["graph_explore", "graph_feedback"]);
}

#[test]
fn the_default_surface_stays_within_its_byte_budget() {
    // Measured before the contract: 21 tools, 16974 bytes. After: 17852 bytes, the three
    // short arguments of each read-only tool. Keep the whole surface under 20 KB.
    let tools = list_tools(ToolSurface::Explore);
    assert_eq!(tools.as_array().unwrap().len(), 23);
    let bytes = serde_json::to_string(&tools).unwrap().len();
    assert!(bytes < 20_000, "the default tool surface is {bytes} bytes");
}
