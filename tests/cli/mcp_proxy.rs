#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::Utf8PathBuf;
use serde_json::{Value, json};

use crate::common::{hall_root, ivar};

/// A hall with a `url` server `linear` with an `oauth` block, a `url` server
/// `open` with none and a stdio server `files` running `cat`.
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
        &["mcp", "add", "files", "--command", "cat"],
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

#[test]
fn proxy_refuses_an_unknown_server() {
    let server = "ghost";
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
        stderr.contains(&format!("`{server}` is not declared in ivar.json")),
        "{stderr}"
    );
    assert!(
        stderr.contains("one of the declared servers: linear, open, files"),
        "{stderr}"
    );
}

#[test]
fn proxy_serves_a_stdio_server_by_running_its_command() {
    let (_guard, root) = hall();
    let input = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n";

    let output = ivar()
        .current_dir(&root)
        .args(["mcp", "proxy", "files"])
        .write_stdin(input)
        .assert()
        .code(0)
        .get_output()
        .clone();

    assert_eq!(String::from_utf8_lossy(&output.stdout), input);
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

/// The proxy becomes the stdio server, so its exit code is the server's.
#[cfg(unix)]
#[test]
fn proxy_ends_with_the_stdio_servers_exit_code() {
    let (_guard, root) = hall();
    let path = root.join("ivar.json");
    let mut manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest["mcp"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "exits", "type": "local", "command": "sh", "args": ["-c", "exit 7"]}));
    std::fs::write(&path, manifest.to_string()).unwrap();

    ivar()
        .current_dir(&root)
        .args(["mcp", "proxy", "exits"])
        .assert()
        .code(7);
}

/// `auth: oauth` with no `oauth` block still declares a login: without a token
/// every request gets the login error and nothing reaches the server.
#[test]
fn proxy_asks_for_a_login_on_an_auth_only_server_and_sends_nothing() {
    let (_guard, root) = hall();
    let upstream = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    upstream.set_nonblocking(true).unwrap();
    let url = format!("http://{}/mcp", upstream.local_addr().unwrap());
    let path = root.join("ivar.json");
    let mut manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest["mcp"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "gated", "type": "http", "url": url, "auth": "oauth"}));
    std::fs::write(&path, manifest.to_string()).unwrap();

    let output = ivar()
        .current_dir(&root)
        .args(["mcp", "proxy", "gated"])
        .write_stdin("{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n")
        .assert()
        .code(0)
        .get_output()
        .clone();

    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        reply["error"]["message"],
        "no usable token for `gated`: run `ivar mcp auth gated`"
    );
    assert!(upstream.accept().is_err(), "the proxy reached the server");
}

/// A command that cannot start is reported, not exec'd into.
#[test]
fn proxy_reports_a_stdio_command_that_cannot_start() {
    let (_guard, root) = hall();
    let path = root.join("ivar.json");
    let mut manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest["mcp"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "ghost", "type": "local", "command": "ivar-test-no-such-binary"}));
    std::fs::write(&path, manifest.to_string()).unwrap();

    let output = ivar()
        .current_dir(&root)
        .args(["mcp", "proxy", "ghost"])
        .assert()
        .failure()
        .get_output()
        .clone();

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("could not start `ivar-test-no-such-binary` for `ghost`: "),
        "{stderr}"
    );
    assert_eq!(
        stderr.matches("ivar-test-no-such-binary").count(),
        2,
        "the command is named once in the sentence and once in the fix: {stderr}"
    );
}

/// On Linux the proxy is replaced by the stdio server: the server's PID is
/// the one the provider spawned.
#[cfg(target_os = "linux")]
#[test]
fn proxy_is_replaced_by_the_stdio_server_on_linux() {
    let (_guard, root) = hall();
    let path = root.join("ivar.json");
    let mut manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest["mcp"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "pid", "type": "local", "command": "sh", "args": ["-c", "echo $$"]}));
    std::fs::write(&path, manifest.to_string()).unwrap();

    let child = std::process::Command::new(env!("CARGO_BIN_EXE_ivar"))
        .current_dir(&root)
        .env("IVAR_NO_UPDATE_CHECK", "1")
        .env("HOME", crate::common::test_home())
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("IVAR_FEATURE")
        .args(["mcp", "proxy", "pid"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let spawned = child.id();
    let output = child.wait_with_output().unwrap();

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        spawned.to_string()
    );
}
