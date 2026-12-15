#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;

use super::*;
use crate::domain::mcp::McpServerDef;
use crate::store::layout::Layout;
use crate::test_support::utf8_temp_dir;

#[test]
fn env_references_resolve_from_the_proxys_environment() {
    let lookup = |name: &str| (name == "TOKEN").then(|| "t0k".to_owned());
    assert_eq!(resolve_env("{env:TOKEN}", lookup), "t0k");
    assert_eq!(resolve_env("${TOKEN}", lookup), "t0k");
    assert_eq!(resolve_env("Bearer ${TOKEN}", lookup), "Bearer t0k");
    assert_eq!(resolve_env("plain", lookup), "plain");
    assert_eq!(resolve_env("${MISSING}", lookup), "");
}

#[test]
fn a_shell_default_stands_in_for_an_unset_or_empty_variable() {
    let lookup = |name: &str| match name {
        "TOKEN" => Some("t0k".to_owned()),
        "EMPTY" => Some(String::new()),
        _ => None,
    };
    assert_eq!(resolve_env("${TOKEN:-fallback}", lookup), "t0k");
    assert_eq!(resolve_env("${MISSING:-fallback}", lookup), "fallback");
    assert_eq!(resolve_env("${EMPTY:-fallback}", lookup), "fallback");
    assert_eq!(resolve_env("${MISSING:-}", lookup), "");
    assert_eq!(resolve_env("a${MISSING:-b}c", lookup), "abc");
}

/// The process replaced by `ivar mcp proxy` is this command: the CLI test
/// `proxy_serves_a_stdio_server_by_running_its_command` runs it for real.
#[test]
fn the_command_is_the_declared_one_run_from_the_hall_root() {
    let (_dir, root) = utf8_temp_dir();
    let server = McpServerDef::new("files", "local")
        .command("npx")
        .args(vec!["-y".to_owned(), "server".to_owned()])
        .env(BTreeMap::from([(
            "GREETING".to_owned(),
            "${WHO:-hello}".to_owned(),
        )]));

    let built = command(&Layout::at(root.clone()), &server, |_| None);

    assert_eq!(built.program(), "npx");
    assert_eq!(built.arguments(), ["-y", "server"]);
    assert_eq!(built.working_dir(), Some(root.as_path()));
    assert_eq!(built.envs(), [("GREETING".to_owned(), "hello".to_owned())]);
}

#[test]
fn a_command_that_does_not_exist_is_a_coded_failure() {
    let (_dir, root) = utf8_temp_dir();
    let server = McpServerDef::new("ghost", "local").command("ivar-test-no-such-binary");

    let failure = serve_stdio(&Layout::at(root), &server).unwrap_err();

    assert_eq!(failure.code, "mcp_proxy.spawn_failed");
    assert!(failure.what.contains("ivar-test-no-such-binary"));
}
