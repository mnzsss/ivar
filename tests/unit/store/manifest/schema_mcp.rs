//! Unit tests for the MCP `oneOf` branches of `crate::store::manifest::schema`.
//!
//! Split from `schema.rs` to stay under the file size limit.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use serde_json::{Value, json};

use super::tests::{find_mcp_branch, mcp_one_of, schema};

// -- MCP oneOf: http and local branches -----------------------------------

#[test]
fn mcp_is_one_of_two_branches() {
    let s = schema();
    let branches = mcp_one_of(&s);
    assert_eq!(branches.len(), 2, "mcp oneOf must have exactly 2 branches");
}

#[test]
fn mcp_http_branch_requires_url() {
    let s = schema();
    let http_branch = find_mcp_branch(&s, "http");

    let required: Vec<&str> = http_branch
        .get("required")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    assert!(required.contains(&"name"), "http branch must require name");
    assert!(required.contains(&"type"), "http branch must require type");
    assert!(required.contains(&"url"), "http branch must require url");
}

#[test]
fn mcp_http_branch_forbids_command_args_env_by_absence() {
    let s = schema();
    let http_branch = find_mcp_branch(&s, "http");

    // The http branch must not define command, args, or env as properties,
    // and must be a closed object (additionalProperties: false).
    let props = http_branch
        .get("properties")
        .expect("http branch must have properties");
    assert!(
        props.get("command").is_none(),
        "http branch must not have command in properties"
    );
    assert!(
        props.get("args").is_none(),
        "http branch must not have args in properties"
    );
    assert!(
        props.get("env").is_none(),
        "http branch must not have env in properties"
    );
    assert_eq!(
        http_branch.get("additionalProperties"),
        Some(&json!(false)),
        "http branch must be closed"
    );
}

#[test]
fn mcp_local_branch_requires_command() {
    let s = schema();
    let local_branch = find_mcp_branch(&s, "local");

    let required: Vec<&str> = local_branch
        .get("required")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    assert!(required.contains(&"name"), "local branch must require name");
    assert!(required.contains(&"type"), "local branch must require type");
    assert!(
        required.contains(&"command"),
        "local branch must require command"
    );
}

#[test]
fn mcp_local_branch_forbids_url_by_absence() {
    let s = schema();
    let local_branch = find_mcp_branch(&s, "local");

    // The local branch must not define url as a property,
    // and must be a closed object (additionalProperties: false).
    let props = local_branch
        .get("properties")
        .expect("local branch must have properties");
    assert!(
        props.get("url").is_none(),
        "local branch must not have url in properties"
    );
    assert_eq!(
        local_branch.get("additionalProperties"),
        Some(&json!(false)),
        "local branch must be closed"
    );
}

// -- MCP branches are closed objects --------------------------------------

#[test]
fn mcp_branches_are_closed_objects() {
    let s = schema();
    for branch in mcp_one_of(&s) {
        assert_eq!(
            branch.get("additionalProperties"),
            Some(&json!(false)),
            "MCP branch must be a closed object"
        );
    }
}

// -- MCP type-schema binding -----------------------------------------------

/// Fails if a field is added to or removed from `McpServerDef` without
/// the oneOf branches being updated. Obtains the derived property key set
/// directly from `schemars::schema_for!(McpServerDef)` (before the
/// override) and asserts it equals the union of the http and local branch
/// property keys.
#[test]
fn mcp_branches_cover_derived_mcp_server_def_fields() {
    let derived = schemars::schema_for!(crate::domain::mcp::McpServerDef);
    let derived_schema =
        serde_json::to_value(&derived).expect("McpServerDef schema must serialize");
    let derived_props = derived_schema
        .get("properties")
        .expect("McpServerDef must have properties");
    let mut derived_keys: Vec<String> =
        derived_props.as_object().unwrap().keys().cloned().collect();
    derived_keys.sort();

    let s = schema();
    let branches = mcp_one_of(&s);
    let mut branch_keys: Vec<String> = Vec::new();
    for branch in branches {
        if let Some(props) = branch.get("properties") {
            for key in props.as_object().unwrap().keys() {
                if !branch_keys.contains(key) {
                    branch_keys.push(key.clone());
                }
            }
        }
    }
    branch_keys.sort();

    assert_eq!(
        derived_keys, branch_keys,
        "MCP oneOf branches must cover exactly the fields of McpServerDef \
         (including the serde rename of type_ to type). \
         Derived keys: {derived_keys:?}, branch keys: {branch_keys:?}. \
         If a field was added to or removed from McpServerDef in \
         src/domain/mcp.rs, update the oneOf branches in \
         src/store/manifest/schema.rs"
    );
}

// -- Structural validation of representative values -----------------------

#[test]
fn accepted_http_mcp_value_structurally() {
    let s = schema();
    let http_branch = find_mcp_branch(&s, "http");

    let props = http_branch.get("properties").unwrap();
    assert!(props.get("name").is_some(), "http must have name");
    assert!(props.get("type").is_some(), "http must have type");
    assert!(props.get("url").is_some(), "http must have url");
    assert!(props.get("oauth").is_some(), "http must have oauth");
}

#[test]
fn the_http_branch_declares_auth_as_an_oauth_enum() {
    let s = schema();
    let http_branch = find_mcp_branch(&s, "http");

    let auth = http_branch.pointer("/properties/auth").unwrap();
    assert_eq!(auth.get("enum"), Some(&json!(["oauth"])));
    assert!(
        s.pointer("/$defs/McpAuth").is_none(),
        "the inlined `auth` must not leave a dead McpAuth definition"
    );
}

#[test]
fn accepted_local_mcp_value_structurally() {
    let s = schema();
    let local_branch = find_mcp_branch(&s, "local");

    let props = local_branch.get("properties").unwrap();
    assert!(props.get("name").is_some(), "local must have name");
    assert!(props.get("type").is_some(), "local must have type");
    assert!(props.get("command").is_some(), "local must have command");
    assert!(props.get("args").is_some(), "local must have args");
    assert!(props.get("oauth").is_some(), "local must have oauth");
}

#[test]
fn rejected_stdio_is_not_in_mcp_one_of() {
    let s = schema();
    let has_stdio = mcp_one_of(&s).iter().any(|b| {
        b.get("properties")
            .and_then(|p| p.get("type"))
            .and_then(|t| t.get("const"))
            .and_then(|c| c.as_str())
            == Some("stdio")
    });
    assert!(!has_stdio, "stdio must not appear as a valid MCP transport");
}

#[test]
fn rejected_sse_is_not_in_mcp_one_of() {
    let s = schema();
    let has_sse = mcp_one_of(&s).iter().any(|b| {
        b.get("properties")
            .and_then(|p| p.get("type"))
            .and_then(|t| t.get("const"))
            .and_then(|c| c.as_str())
            == Some("sse")
    });
    assert!(!has_sse, "sse must not appear as a valid MCP transport");
}
