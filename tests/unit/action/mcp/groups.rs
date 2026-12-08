#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::action::graph::mcp::{ToolSurface, list_tools};

#[test]
fn every_tool_the_server_lists_belongs_to_exactly_one_group() {
    let tools = list_tools(ToolSurface::All);
    for tool in tools.as_array().unwrap() {
        let name = tool["name"].as_str().unwrap();
        assert!(ToolGroup::of(name).is_some(), "{name} is in no group");
    }
}

#[test]
fn the_groups_split_the_tools_as_documented() {
    let group = |tool: &str| ToolGroup::of(tool).unwrap().name();
    assert_eq!(group("graph_explore"), "graph");
    assert_eq!(group("get_callers"), "graph");
    assert_eq!(group("graph_feedback"), "graph");
    assert_eq!(group("memory_query"), "memory.read");
    assert_eq!(group("memory_lint"), "memory.read");
    assert_eq!(group("memory_write_page"), "memory.write");
    assert_eq!(group("memory_review"), "memory.write");
    assert_eq!(group("memory_handoff_begin"), "handoff");
    assert_eq!(group("memory_message_pop"), "handoff");
    assert_eq!(group("context_inspect"), "context");
    assert_eq!(ToolGroup::of("something_else"), None);
}

#[test]
fn names_round_trip_and_unknown_names_list_the_known_ones() {
    for group in ToolGroup::ALL {
        assert_eq!(group.name().parse::<ToolGroup>().unwrap(), group);
        assert_eq!(group.to_string(), group.name());
    }
    let error = "memory".parse::<ToolGroup>().unwrap_err();
    assert!(
        error.contains("graph, memory.read, memory.write, handoff, context"),
        "{error}"
    );
    assert_eq!(
        parse_groups("graph, memory.read,").unwrap(),
        [ToolGroup::Graph, ToolGroup::MemoryRead]
    );
    assert!(parse_groups("graph,nope").is_err());
}
