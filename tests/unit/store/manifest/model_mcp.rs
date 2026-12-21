//! Unit tests for the MCP server definitions of `crate::store::manifest::model`.
//!
//! Split from `model.rs` to stay under the file size limit.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::tests::{empty_manifest, mcp_server};
use super::*;
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::test_support::utf8_temp_dir;

// -- MCP server definitions ----------------------------------------------

#[test]
fn a_manifest_without_mcp_servers_reports_an_empty_slice() {
    let manifest = empty_manifest();

    assert!(manifest.mcp_servers().is_empty());
}

#[test]
fn with_mcp_servers_carries_the_definitions_into_the_manifest() {
    let manifest = empty_manifest()
        .with_mcp_servers(vec![mcp_server("docs"), mcp_server("sentry")])
        .unwrap();

    assert_eq!(manifest.mcp_servers().len(), 2);
    assert_eq!(manifest.mcp_servers()[0].name, "docs");
    assert_eq!(manifest.mcp_servers()[1].name, "sentry");
}

#[test]
fn with_mcp_servers_rejects_duplicate_names() {
    let error = empty_manifest()
        .with_mcp_servers(vec![mcp_server("docs"), mcp_server("docs")])
        .unwrap_err();

    match error {
        Error::DuplicateMcpServerName { name } => assert_eq!(name, "docs"),
        other => panic!("expected DuplicateMcpServerName, got {other:?}"),
    }
}

#[test]
fn an_empty_server_list_is_stored_as_absent_and_omits_the_key() {
    let manifest = empty_manifest()
        .with_mcp_servers(vec![])
        .unwrap()
        .with_mcp_servers(vec![mcp_server("docs")])
        .unwrap()
        .with_mcp_servers(vec![])
        .unwrap();

    assert!(manifest.mcp_servers().is_empty());

    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    Manifest::write(&layout, &manifest).unwrap();
    let on_disk = fs::read_text(&layout.manifest()).unwrap().unwrap();
    assert!(
        !on_disk.contains("mcp"),
        "an absent mcp list must stay off disk: {on_disk}"
    );
}

#[test]
fn mcp_servers_round_trip_through_write_and_read() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let manifest = empty_manifest()
        .with_mcp_servers(vec![mcp_server("docs")])
        .unwrap();

    Manifest::write(&layout, &manifest).unwrap();

    let read_back = Manifest::read(&layout).unwrap().unwrap();
    assert_eq!(read_back, manifest);
    assert_eq!(read_back.mcp_servers()[0].name, "docs");
}

#[test]
fn invalid_mcp_configurations_are_rejected_on_read() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);

    // Test cases for invalid MCP configurations:
    // 1. http without url
    // 2. http with empty url
    // 3. http carrying command/args/env
    // 4. local without command
    // 5. local with empty command
    // 6. local carrying url
    // 7. args without command

    let invalid_configs = vec![
        r#"{"version":3,"name":"acme","providers":{"available":["claude-code"],"default":"claude-code"},"repos":[],"integration":{"via":"local","strategy":"squash"},"mcp":[{"name":"http-no-url","type":"http"}]}"#,
        r#"{"version":3,"name":"acme","providers":{"available":["claude-code"],"default":"claude-code"},"repos":[],"integration":{"via":"local","strategy":"squash"},"mcp":[{"name":"http-empty-url","type":"http","url":"  "}]}"#,
        r#"{"version":3,"name":"acme","providers":{"available":["claude-code"],"default":"claude-code"},"repos":[],"integration":{"via":"local","strategy":"squash"},"mcp":[{"name":"http-with-cmd","type":"http","url":"http://x","command":"ls"}]}"#,
        r#"{"version":3,"name":"acme","providers":{"available":["claude-code"],"default":"claude-code"},"repos":[],"integration":{"via":"local","strategy":"squash"},"mcp":[{"name":"local-no-cmd","type":"local"}]}"#,
        r#"{"version":3,"name":"acme","providers":{"available":["claude-code"],"default":"claude-code"},"repos":[],"integration":{"via":"local","strategy":"squash"},"mcp":[{"name":"local-empty-cmd","type":"local","command":"  "}]}"#,
        r#"{"version":3,"name":"acme","providers":{"available":["claude-code"],"default":"claude-code"},"repos":[],"integration":{"via":"local","strategy":"squash"},"mcp":[{"name":"local-with-url","type":"local","command":"ls","url":"http://x"}]}"#,
        r#"{"version":3,"name":"acme","providers":{"available":["claude-code"],"default":"claude-code"},"repos":[],"integration":{"via":"local","strategy":"squash"},"mcp":[{"name":"local-args-no-cmd","type":"local","args":["-y"]}]}"#,
    ];

    for json in invalid_configs {
        fs::write_text(&layout.manifest(), json).unwrap();
        let error = Manifest::read(&layout).unwrap_err();
        match error {
            Error::InvalidMcpServerDefinition { .. } => {} // Correct
            other => panic!("expected InvalidMcpServerDefinition, got {other:?}"),
        }
    }
}
