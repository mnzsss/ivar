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

#[cfg(unix)]
#[test]
fn the_childs_exit_status_and_environment_come_through() {
    let (_dir, root) = utf8_temp_dir();
    let out = root.join("seen");
    let server = McpServerDef::new("files", "local")
        .command("sh")
        .args(vec![
            "-c".to_owned(),
            format!("printf %s \"$GREETING\" > '{out}'; exit 7"),
        ])
        .env(BTreeMap::from([(
            "GREETING".to_owned(),
            "hello".to_owned(),
        )]));

    let status = serve_stdio(&Layout::at(root.clone()), &server).unwrap();

    assert_eq!(status, 7);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "hello");
}

#[cfg(unix)]
#[test]
fn the_child_runs_from_the_hall_root() {
    let (_dir, root) = utf8_temp_dir();
    let server = McpServerDef::new("pwd", "local")
        .command("sh")
        .args(vec!["-c".to_owned(), "pwd > here".to_owned()]);

    serve_stdio(&Layout::at(root.clone()), &server).unwrap();

    let here = std::fs::read_to_string(root.join("here")).unwrap();
    assert_eq!(
        std::fs::canonicalize(here.trim()).unwrap(),
        std::fs::canonicalize(&root).unwrap()
    );
}

#[test]
fn a_command_that_does_not_exist_is_a_coded_failure() {
    let (_dir, root) = utf8_temp_dir();
    let server = McpServerDef::new("ghost", "local").command("ivar-test-no-such-binary");

    let failure = serve_stdio(&Layout::at(root), &server).unwrap_err();

    assert_eq!(failure.code, "mcp_proxy.spawn_failed");
    assert!(failure.what.contains("ivar-test-no-such-binary"));
}
