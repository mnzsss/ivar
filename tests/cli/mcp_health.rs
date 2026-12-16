#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::Value;

use crate::common::{hall_root, ivar};

const CALL: &str = "{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"tools/call\",\"params\":{\"name\":\"secret-tool\"}}\n";

/// A hall with an HTTP server `open` that cannot be reached and a stdio server
/// `files` running `cat`.
fn hall() -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    for args in [
        &[
            "mcp",
            "add",
            "open",
            "--url",
            "https://mcp.open.invalid/mcp",
        ][..],
        &["mcp", "add", "files", "--command", "cat"],
    ] {
        ivar().current_dir(&root).args(args).assert().success();
    }
    (guard, root)
}

fn proxy(root: &Utf8Path, server: &str) -> String {
    let output = ivar()
        .current_dir(root)
        .args(["mcp", "proxy", server])
        .write_stdin(CALL)
        .assert()
        .code(0)
        .get_output()
        .clone();
    String::from_utf8(output.stdout).unwrap()
}

fn health_files(root: &Utf8Path) -> Vec<std::path::PathBuf> {
    let dir = root.join(".ivar/context/mcp-health");
    match std::fs::read_dir(dir) {
        Ok(entries) => entries.map(|entry| entry.unwrap().path()).collect(),
        Err(_) => Vec::new(),
    }
}

#[test]
fn a_failed_call_is_summarised_without_any_payload() {
    let (_guard, root) = hall();

    let stdout = proxy(&root, "open");

    let reply: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(reply["id"], 9);
    assert!(reply["error"].is_object(), "{stdout}");
    let files = health_files(&root);
    assert_eq!(files.len(), 1, "{files:?}");
    let text = std::fs::read_to_string(&files[0]).unwrap();
    let health: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(health["version"], 1);
    assert_eq!(health["last_outcome"], "failure");
    assert!(health["last_success_at"].is_null());
    for leaked in ["open.invalid", "secret-tool", "error", "\"id\": 9"] {
        assert!(!text.contains(leaked), "{leaked} in {text}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&files[0]).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn a_stdio_server_leaves_no_summary() {
    let (_guard, root) = hall();

    assert_eq!(proxy(&root, "files"), CALL);

    assert!(health_files(&root).is_empty());
}

#[test]
fn nothing_is_written_when_context_telemetry_is_off() {
    let (_guard, root) = hall();
    let path = root.join("ivar.json");
    let mut manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest["context"] = serde_json::json!({"telemetry": false});
    std::fs::write(&path, manifest.to_string()).unwrap();

    let stdout = proxy(&root, "open");

    assert!(stdout.contains("\"error\""), "{stdout}");
    assert!(health_files(&root).is_empty());
}

#[test]
fn removing_the_server_and_forgetting_context_clear_the_summary() {
    let (_guard, root) = hall();
    proxy(&root, "open");
    assert_eq!(health_files(&root).len(), 1);
    ivar()
        .current_dir(&root)
        .args(["mcp", "remove", "open"])
        .assert()
        .success();
    assert!(health_files(&root).is_empty());

    ivar()
        .current_dir(&root)
        .args([
            "mcp",
            "add",
            "open",
            "--url",
            "https://mcp.open.invalid/mcp",
        ])
        .assert()
        .success();
    proxy(&root, "open");
    assert_eq!(health_files(&root).len(), 1);
    ivar()
        .current_dir(&root)
        .args(["context", "forget"])
        .assert()
        .success();
    assert!(health_files(&root).is_empty());
}

#[test]
fn editing_the_server_clears_the_summary() {
    let (_guard, root) = hall();
    proxy(&root, "open");
    assert_eq!(health_files(&root).len(), 1);

    ivar()
        .current_dir(&root)
        .args([
            "mcp",
            "edit",
            "open",
            "--url",
            "https://mcp.other.invalid/mcp",
        ])
        .assert()
        .success();

    assert!(health_files(&root).is_empty());
}
