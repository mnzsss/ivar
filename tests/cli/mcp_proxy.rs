#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::Utf8PathBuf;
use serde_json::{Value, json};

use crate::common::{hall_root, ivar};

/// A hall with a proxied server `linear`, a `url` server `open` with no `oauth`
/// block and a stdio server `files`.
fn hall() -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    for args in [
        &[
            "mcp",
            "add",
            "linear",
            "--url",
            "https://mcp.linear.invalid/mcp",
        ][..],
        &[
            "mcp",
            "add",
            "open",
            "--url",
            "https://mcp.open.invalid/mcp",
        ],
        &["mcp", "add", "files", "--command", "npx"],
    ] {
        ivar().current_dir(&root).args(args).assert().success();
    }
    let path = root.join("ivar.json");
    let mut manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest["mcp"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|server| server["name"] == "linear")
        .unwrap()["oauth"] = json!({"client_id": "cid"});
    std::fs::write(&path, manifest.to_string()).unwrap();
    (guard, root)
}

fn assert_refused(server: &str) {
    let (_guard, root) = hall();
    let output = ivar()
        .current_dir(&root)
        .args(["--json", "mcp", "proxy", server])
        .assert()
        .code(2)
        .get_output()
        .clone();
    let stderr = String::from_utf8(output.stderr).unwrap();

    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    assert!(
        stderr.contains(&format!("`{server}` is not a proxied MCP server")),
        "{stderr}"
    );
    assert!(
        stderr.contains("one of the proxied servers: linear"),
        "{stderr}"
    );
}

#[test]
fn proxy_refuses_an_unknown_server() {
    assert_refused("ghost");
}

#[test]
fn proxy_refuses_a_stdio_server() {
    assert_refused("files");
}

#[test]
fn proxy_refuses_a_url_server_with_no_oauth_block() {
    assert_refused("open");
}

#[test]
fn proxy_without_a_login_writes_only_json_rpc_lines() {
    let (_guard, root) = hall();
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        "\n",
    );

    let output = ivar()
        .current_dir(&root)
        .args(["mcp", "proxy", "linear"])
        .write_stdin(input)
        .assert()
        .code(0)
        .get_output()
        .clone();

    let lines: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).expect("a JSON-RPC line"))
        .collect();
    let error = |id: i64| json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":"no usable token for `linear`: run `ivar mcp auth linear`"}});
    assert_eq!(lines, [error(1), error(2)]);
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
}
