#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use super::*;
use crate::domain::context::profile::{Choice, Resolved};

fn names(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

fn deny(items: &[&str]) -> Selection {
    Selection::Deny(names(items))
}

fn allow(items: &[&str]) -> Selection {
    Selection::Allow(names(items))
}

#[test]
fn a_layer_only_narrows() {
    assert_eq!(narrow(&deny(&["a"]), &deny(&["b"])), deny(&["a", "b"]));
    assert_eq!(
        narrow(&allow(&["a", "b"]), &allow(&["b", "c"])),
        allow(&["b"])
    );
    assert_eq!(narrow(&allow(&["a", "b"]), &deny(&["b"])), allow(&["a"]));
    // The profile cannot bring back what the server's own list excludes.
    assert_eq!(narrow(&deny(&["a"]), &allow(&["a", "b"])), allow(&["b"]));
}

#[test]
fn claude_rules_spell_deny_lists_and_report_allow_lists_as_unsupported() {
    let filters = vec![
        ServerFilter {
            server: "acme-docs".to_owned(),
            selection: deny(&["delete", "drop"]),
        },
        ServerFilter {
            server: "acme-db".to_owned(),
            selection: allow(&["read"]),
        },
    ];
    let (rules, unsupported) = claude_rules(&filters);
    assert_eq!(rules, ["mcp__acme-docs__delete", "mcp__acme-docs__drop"]);
    assert_eq!(unsupported, ["acme-db"]);
}

#[test]
fn an_unfiltered_server_has_no_filter() {
    let hall = HallName::new("acme").unwrap();
    let profile = Resolved::implicit(Choice::Implicit);
    let server: McpServerDef = serde_json::from_value(serde_json::json!({
        "name": "docs", "type": "http", "url": "https://example.com/mcp"
    }))
    .unwrap();
    assert!(effective(&[server], &profile, &hall).is_empty());
}

#[test]
fn the_server_filter_is_the_floor_for_the_effective_one() {
    let hall = HallName::new("acme").unwrap();
    let profile = Resolved::implicit(Choice::Implicit);
    let server: McpServerDef = serde_json::from_value(serde_json::json!({
        "name": "docs", "type": "http", "url": "https://example.com/mcp",
        "tools": {"deny": ["drop"]}
    }))
    .unwrap();
    let filters = effective(&[server], &profile, &hall);
    assert_eq!(
        filters,
        [ServerFilter {
            server: "acme-docs".to_owned(),
            selection: deny(&["drop"])
        }]
    );
}

#[test]
fn the_owned_prefix_matches_every_rule_for_the_hall() {
    let hall = HallName::new("acme").unwrap();
    assert!(claude_rule("acme-docs", "t").starts_with(&claude_owned_prefix(&hall)));
}

#[test]
fn a_suggestion_names_the_heaviest_tools_with_their_bytes() {
    let tools: Vec<(String, u64)> = [("a", 10), ("b", 500), ("c", 300), ("d", 40), ("e", 300)]
        .into_iter()
        .map(|(n, b)| (n.to_owned(), b))
        .collect();
    let s = suggest("docs", &tools).unwrap();
    let named: Vec<&str> = s.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(named, ["b", "c", "e"]);
    assert_eq!((s.bytes, s.server_bytes, s.tool_count), (1100, 1150, 5));
    let text = s.describe();
    assert!(text.contains("b (500 bytes)"), "{text}");
    assert!(text.contains("Nothing is hidden"), "{text}");
    assert!(text.contains("not a permission"), "{text}");
}

#[test]
fn a_small_server_gets_no_suggestion() {
    let tools = vec![("a".to_owned(), 10), ("b".to_owned(), 20)];
    assert_eq!(suggest("docs", &tools), None);
}
