//! `ivar mcp status --explain`, driving the compiled binary: nothing is called
//! over the network, and a saved credential is never taken for a success.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::Value;

use crate::common::{hall_root, ivar};

const CALL: &str =
    "{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"tools/call\",\"params\":{\"name\":\"t\"}}\n";

/// An open HTTP server `open`, a stdio server `files`, and `figma`, which
/// declares a login.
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
        &["mcp", "add", "figma"],
    ] {
        ivar().current_dir(&root).args(args).assert().success();
    }
    edit_manifest(&root, |manifest| {
        manifest["providers"] =
            serde_json::json!({"available": ["claude-code", "opencode"], "default": "claude-code"});
        for server in manifest["mcp"].as_array_mut().unwrap() {
            if server["name"] == "figma" {
                server["auth"] = "oauth".into();
            }
        }
    });
    (guard, root)
}

fn edit_manifest(root: &Utf8Path, change: impl FnOnce(&mut Value)) {
    let path = root.join("ivar.json");
    let mut manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    change(&mut manifest);
    std::fs::write(&path, manifest.to_string()).unwrap();
}

fn explain(root: &Utf8Path, extra: &[&str]) -> Value {
    let mut args = vec!["mcp", "status", "--explain", "--json"];
    args.extend_from_slice(extra);
    let output = ivar()
        .current_dir(root)
        .env_remove("IVAR_SESSION_ID")
        .args(args)
        .assert()
        .success()
        .get_output()
        .clone();
    serde_json::from_slice(&output.stdout).unwrap()
}

fn rows(value: &Value) -> Vec<&Value> {
    let found = value["data"]["rows"]
        .as_array()
        .or_else(|| value["rows"].as_array())
        .unwrap_or_else(|| panic!("no rows in {value}"));
    found.iter().collect()
}

fn proxy_one_call(root: &Utf8Path, server: &str) {
    ivar()
        .current_dir(root)
        .args(["mcp", "proxy", server])
        .write_stdin(CALL)
        .assert()
        .code(0);
}

fn health_file(root: &Utf8Path) -> std::path::PathBuf {
    let dir = root.join(".ivar/context/mcp-health");
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(files.len(), 1, "{files:?}");
    files.remove(0)
}

fn save_login(root: &Utf8Path, server: &str, label: Option<&str>) {
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("ivar.json")).unwrap()).unwrap();
    let url = manifest["mcp"]
        .as_array()
        .unwrap()
        .iter()
        .find(|declared| declared["name"] == server)
        .unwrap()["url"]
        .clone();
    let token = serde_json::json!({
        "server_url": url,
        "token_endpoint": "https://auth.invalid/token",
        "resource": null,
        "client_id": "c",
        "client_secret": null,
        "auth_mode": "none",
        "access_token": "SECRET-ACCESS",
        "refresh_token": null,
        "expires_at": null,
        "account_label": label,
        "login_id": "login-1",
    });
    let dir = root.join(".ivar/secrets/mcp-tokens");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{server}.json"));
    std::fs::write(&path, token.to_string()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
}

#[test]
fn without_explain_the_output_has_no_diagnostic() {
    let (_guard, root) = hall();
    let output = ivar()
        .current_dir(&root)
        .args(["mcp", "status", "--json"])
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(!text.contains("diagnostic"), "{text}");
}

#[test]
fn the_same_configuration_is_explained_for_two_providers() {
    let (_guard, root) = hall();
    let value = explain(&root, &["open"]);
    let open: Vec<&Value> = rows(&value);
    assert!(open.len() >= 2, "{value}");
    let providers: std::collections::BTreeSet<&str> = open
        .iter()
        .map(|row| row["provider"].as_str().unwrap())
        .collect();
    assert!(providers.len() >= 2, "{providers:?}");
    for row in open {
        let d = &row["diagnostic"];
        assert_eq!(d["origin"]["kind"], "hall_manifest");
        assert_eq!(d["transport"], "http");
        assert_eq!(d["observation_scope"], "server");
        // No session proves a profile.
        assert_eq!(d["profile"]["chosen_by"], "unknown");
        assert!(d["profile"]["name"].is_null());
        assert_eq!(d["last_result"]["status"], "unknown");
    }
}

#[test]
fn stdio_reports_an_unknown_result_with_its_reason() {
    let (_guard, root) = hall();
    let value = explain(&root, &["files"]);
    for row in rows(&value) {
        let d = &row["diagnostic"];
        assert_eq!(d["transport"], "local");
        assert_eq!(d["last_result"]["status"], "unknown");
        assert_eq!(d["last_result"]["reason"], "stdio_passthrough");
        assert_eq!(d["account"]["source"], "not_applicable");
        assert_eq!(row["state"], "not-applicable");
    }
}

#[test]
fn a_saved_credential_without_a_call_is_unknown_not_a_success() {
    let (_guard, root) = hall();
    save_login(&root, "figma", Some("work"));
    let value = explain(&root, &["figma"]);
    let figma = rows(&value)[0];
    assert_eq!(figma["state"], "authenticated");
    let d = &figma["diagnostic"];
    assert_eq!(d["account"]["label"], "work");
    assert_eq!(d["account"]["source"], "user_label");
    assert_eq!(d["last_result"]["status"], "unknown");
    assert_eq!(d["last_result"]["reason"], "no_observed_call");
    assert!(d["last_success"]["at"].is_null());
    assert!(!value.to_string().contains("SECRET-ACCESS"));
}

#[test]
fn a_stored_key_shows_its_label_on_a_server_with_no_declared_login() {
    let (_guard, root) = hall();
    let before = explain(&root, &["open"]);
    assert_eq!(
        rows(&before)[0]["diagnostic"]["account"]["source"],
        "not_applicable"
    );

    save_login(&root, "open", Some("work"));
    let value = explain(&root, &["open"]);
    let d = &rows(&value)[0]["diagnostic"];
    assert_eq!(d["account"]["label"], "work");
    assert_eq!(d["account"]["source"], "user_label");
    assert!(!value.to_string().contains("SECRET-ACCESS"));
}

#[test]
fn a_recent_failure_is_told_apart_from_the_last_success() {
    let (_guard, root) = hall();
    proxy_one_call(&root, "open");
    let value = explain(&root, &["open"]);
    let d = &rows(&value)[0]["diagnostic"];
    assert_eq!(d["last_result"]["status"], "failure");
    assert!(d["last_result"]["at"].is_u64());
    assert!(d["last_success"]["at"].is_null());

    // A success seen earlier than the failure.
    let path = health_file(&root);
    let mut health: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let failed_at = health["last_result_at"].as_u64().unwrap();
    health["last_success_at"] = (failed_at - 5).into();
    std::fs::write(&path, health.to_string()).unwrap();

    let value = explain(&root, &["open"]);
    let d = &rows(&value)[0]["diagnostic"];
    assert_eq!(d["last_result"]["status"], "failure");
    assert_eq!(d["last_success"]["at"], failed_at - 5);
}

#[test]
fn a_changed_definition_drops_the_old_observation() {
    let (_guard, root) = hall();
    proxy_one_call(&root, "open");
    ivar()
        .current_dir(&root)
        .args(["mcp", "edit", "open", "--url", "https://other.invalid/mcp"])
        .assert()
        .success();
    let value = explain(&root, &["open"]);
    assert_eq!(
        rows(&value)[0]["diagnostic"]["last_result"]["status"],
        "unknown"
    );
}

#[test]
fn telemetry_off_shows_disabled() {
    let (_guard, root) = hall();
    proxy_one_call(&root, "open");
    let health_path = health_file(&root);
    let mut health: Value =
        serde_json::from_str(&std::fs::read_to_string(&health_path).unwrap()).unwrap();
    let seen = health["last_result_at"].as_u64().unwrap();
    health["last_success_at"] = (seen - 5).into();
    std::fs::write(&health_path, health.to_string()).unwrap();
    let path = root.join("ivar.json");
    let mut manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest["context"] = serde_json::json!({ "telemetry": false });
    std::fs::write(&path, manifest.to_string()).unwrap();

    let value = explain(&root, &["open"]);
    let d = &rows(&value)[0]["diagnostic"];
    assert_eq!(d["last_result"]["status"], "disabled");
    assert!(d["last_success"]["at"].is_null());
}

#[test]
fn the_human_table_gains_a_block_per_row() {
    let (_guard, root) = hall();
    let output = ivar()
        .current_dir(&root)
        .env_remove("IVAR_SESSION_ID")
        .args(["mcp", "status", "files", "--explain", "--live"])
        .assert()
        .success()
        .get_output()
        .clone();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("stdio_passthrough"), "{text}");
    assert!(text.contains("ivar.json:mcp"), "{text}");
}
