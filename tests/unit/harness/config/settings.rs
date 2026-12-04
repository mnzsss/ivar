#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::domain::name::HallName;
use crate::infra::fs;
use crate::test_support::utf8_temp_dir;

fn acme() -> HallName {
    HallName::new("acme").unwrap()
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn materialise_preserves_user_permissions_and_sandbox() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    fs::write_text(
        &path,
        r#"{
  "permissions": {
    "allow": ["Bash(npm run *)"],
    "deny": ["Read(./.env)"]
  },
  "sandbox": {
    "image": "node:20"
  }
}"#,
    )
    .unwrap();

    let change = materialise_settings(&path, &acme(), &[]).unwrap();
    assert_eq!(change, Change::Updated);

    let doc: serde_json::Value =
        serde_json::from_str(&fs::read_text(&path).unwrap().unwrap()).unwrap();
    assert!(doc.get("env").is_none(), "settings carry no env: {doc}");
    // Claude Code's schema: each entry is a matcher + a `hooks` array.
    for event in ["SessionStart", "PreToolUse"] {
        let entry = &doc["hooks"][event][0];
        assert!(
            entry["matcher"].is_string(),
            "{event} entry needs a matcher"
        );
        assert!(
            entry["hooks"][0]["command"].is_string(),
            "{event} entry needs a hooks array"
        );
    }
    // The user's keys survive byte-for-byte in shape.
    assert_eq!(doc["permissions"]["allow"][0], "Bash(npm run *)");
    assert_eq!(doc["permissions"]["deny"][0], "Read(./.env)");
    assert_eq!(doc["sandbox"]["image"], "node:20");
}

#[test]
fn materialise_is_idempotent() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");

    let first = materialise_settings(&path, &acme(), &[]).unwrap();
    assert_eq!(first, Change::Created);

    let second = materialise_settings(&path, &acme(), &[]).unwrap();
    assert_eq!(second, Change::Unchanged);
}

#[test]
fn remove_settings_deletes_file_when_only_ivar_keys() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    materialise_settings(&path, &acme(), &[]).unwrap();

    let change = remove_settings(&path, &acme()).unwrap();
    assert_eq!(change, Change::Removed);
    assert!(!path.exists());
}

#[test]
fn remove_settings_preserves_user_keys() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    fs::write_text(
        &path,
        r#"{
  "permissions": { "allow": ["Bash(npm run *)"] },
  "env": { "IVAR_HALL": "/tmp/acme" },
  "hooks": { "SessionStart": [] }
}"#,
    )
    .unwrap();

    let change = remove_settings(&path, &acme()).unwrap();
    assert_eq!(change, Change::Removed);

    let doc: serde_json::Value =
        serde_json::from_str(&fs::read_text(&path).unwrap().unwrap()).unwrap();
    assert_eq!(doc["permissions"]["allow"][0], "Bash(npm run *)");
    assert!(doc.get("env").is_none());
    assert!(doc.get("hooks").is_none());
}

fn read_doc(path: &Utf8Path) -> serde_json::Value {
    serde_json::from_str(&fs::read_text(path).unwrap().unwrap()).unwrap()
}

#[test]
fn materialise_writes_no_ivar_hall() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");

    materialise_settings(&path, &acme(), &[]).unwrap();

    let doc = read_doc(&path);
    assert!(doc.pointer("/env/IVAR_HALL").is_none(), "{doc}");
    assert!(doc.get("env").is_none(), "{doc}");
}

#[test]
fn materialise_keeps_user_env_and_strips_legacy_ivar_hall() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    fs::write_text(&path, r#"{ "env": { "FOO": "1", "IVAR_HALL": "acme" } }"#).unwrap();

    assert_eq!(
        materialise_settings(&path, &acme(), &[]).unwrap(),
        Change::Updated
    );

    assert_eq!(read_doc(&path)["env"], serde_json::json!({ "FOO": "1" }));
}

#[test]
fn materialise_drops_env_left_empty_by_legacy_ivar_hall() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    fs::write_text(&path, r#"{ "env": { "IVAR_HALL": "acme" } }"#).unwrap();

    materialise_settings(&path, &acme(), &[]).unwrap();

    assert!(read_doc(&path).get("env").is_none());
}

#[test]
fn remove_settings_strips_legacy_ivar_hall_and_keeps_user_env() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    fs::write_text(&path, r#"{ "env": { "FOO": "1", "IVAR_HALL": "acme" } }"#).unwrap();

    assert_eq!(remove_settings(&path, &acme()).unwrap(), Change::Removed);

    assert_eq!(read_doc(&path)["env"], serde_json::json!({ "FOO": "1" }));
}

#[test]
fn remove_settings_on_absent_file_is_unchanged() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");

    assert_eq!(remove_settings(&path, &acme()).unwrap(), Change::Unchanged);
}

#[test]
fn a_non_object_file_is_refused() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    fs::write_text(&path, r#""just a string""#).unwrap();

    let result = materialise_settings(&path, &acme(), &[]);
    assert!(result.is_err());
}

#[test]
fn materialise_turns_off_harness_attribution() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    fs::write_text(&path, r#"{ "attribution": { "commit": "x", "pr": "y" } }"#).unwrap();

    materialise_settings(&path, &acme(), &[]).unwrap();

    let doc: serde_json::Value =
        serde_json::from_str(&fs::read_text(&path).unwrap().unwrap()).unwrap();
    assert_eq!(
        doc["attribution"],
        serde_json::json!({ "commit": "", "pr": "" })
    );
}

#[test]
fn remove_settings_drops_attribution_and_keeps_user_keys() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    fs::write_text(
        &path,
        r#"{ "permissions": { "allow": [] }, "attribution": { "commit": "", "pr": "" } }"#,
    )
    .unwrap();

    assert_eq!(remove_settings(&path, &acme()).unwrap(), Change::Removed);

    let doc: serde_json::Value =
        serde_json::from_str(&fs::read_text(&path).unwrap().unwrap()).unwrap();
    assert!(doc.get("attribution").is_none());
    assert!(doc.get("permissions").is_some());
}

#[test]
fn pre_tool_use_runs_the_guard_then_five_instruction_slices() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    materialise_settings(&path, &acme(), &[]).unwrap();

    let doc = read_doc(&path);
    let entries = doc["hooks"]["PreToolUse"].as_array().unwrap();
    assert_eq!(
        entries.len(),
        1,
        "one entry, so every command runs for the same call: {doc}"
    );
    assert_eq!(entries[0]["matcher"], "");
    let commands: Vec<&str> = entries[0]["hooks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hook| {
            assert_eq!(hook["type"], "command", "{hook}");
            hook["command"].as_str().unwrap()
        })
        .collect();
    assert_eq!(
        commands,
        [
            "ivar guard --provider claude-code",
            "ivar guard --provider claude-code --slice 1",
            "ivar guard --provider claude-code --slice 2",
            "ivar guard --provider claude-code --slice 3",
            "ivar guard --provider claude-code --slice 4",
            "ivar guard --provider claude-code --slice 5",
        ]
    );
}

#[test]
fn an_existing_single_guard_entry_is_rewritten() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    fs::write_text(
        &path,
        r#"{ "hooks": { "PreToolUse": [ { "matcher": "", "hooks": [ { "type": "command", "command": "ivar guard --provider claude-code" } ] } ] } }"#,
    )
    .unwrap();

    assert_eq!(
        materialise_settings(&path, &acme(), &[]).unwrap(),
        Change::Updated
    );
    assert_eq!(
        read_doc(&path)["hooks"]["PreToolUse"][0]["hooks"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
}

#[test]
fn materialise_approves_the_hall_servers_and_keeps_user_names() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    fs::write_text(
        &path,
        r#"{ "enabledMcpjsonServers": ["magnific", "acme-retired"] }"#,
    )
    .unwrap();

    materialise_settings(&path, &acme(), &names(&["acme-docs", "acme-graph"])).unwrap();

    assert_eq!(
        read_doc(&path)["enabledMcpjsonServers"],
        serde_json::json!(["acme-docs", "acme-graph", "magnific"])
    );
}

#[test]
fn materialise_without_servers_or_user_names_writes_no_approval_key() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    fs::write_text(&path, r#"{ "enabledMcpjsonServers": ["acme-retired"] }"#).unwrap();

    materialise_settings(&path, &acme(), &[]).unwrap();

    assert!(read_doc(&path).get("enabledMcpjsonServers").is_none());
}

#[test]
fn materialise_with_the_same_servers_twice_is_unchanged() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    let allowlist = names(&["acme-docs"]);

    assert_eq!(
        materialise_settings(&path, &acme(), &allowlist).unwrap(),
        Change::Created
    );
    assert_eq!(
        materialise_settings(&path, &acme(), &allowlist).unwrap(),
        Change::Unchanged
    );
}

#[test]
fn materialise_replaces_a_non_array_approval_value() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    fs::write_text(&path, r#"{ "enabledMcpjsonServers": true }"#).unwrap();

    materialise_settings(&path, &acme(), &names(&["acme-docs"])).unwrap();

    assert_eq!(
        read_doc(&path)["enabledMcpjsonServers"],
        serde_json::json!(["acme-docs"])
    );
}

#[test]
fn remove_strips_only_the_hall_approvals() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    fs::write_text(
        &path,
        r#"{ "enabledMcpjsonServers": ["acme-docs", "magnific"] }"#,
    )
    .unwrap();

    assert_eq!(remove_settings(&path, &acme()).unwrap(), Change::Removed);
    assert_eq!(
        read_doc(&path)["enabledMcpjsonServers"],
        serde_json::json!(["magnific"])
    );
}

#[test]
fn remove_deletes_a_file_holding_only_ivar_keys_and_hall_approvals() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    materialise_settings(&path, &acme(), &names(&["acme-docs"])).unwrap();

    assert_eq!(remove_settings(&path, &acme()).unwrap(), Change::Removed);
    assert!(!path.exists());
}

const CAPTURE: &str = "ivar memory capture --provider claude-code || true";
const BRIEF: &str = "ivar memory brief --provider claude-code || true";

fn commands(doc: &serde_json::Value, event: &str) -> Vec<String> {
    doc["hooks"][event]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|entry| entry["hooks"].as_array().cloned().unwrap_or_default())
        .filter_map(|hook| hook["command"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn capture_adds_the_four_events_and_one_session_start_entry() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    materialise_settings_with(&path, &acme(), &[], true).unwrap();
    let doc = read_doc(&path);

    for event in [
        "UserPromptSubmit",
        "PostToolUse",
        "PostToolUseFailure",
        "SessionEnd",
    ] {
        assert_eq!(commands(&doc, event), vec![CAPTURE.to_owned()], "{event}");
    }
    assert_eq!(
        commands(&doc, "SessionStart"),
        vec![
            "ivar session env || true".to_owned(),
            CAPTURE.to_owned(),
            BRIEF.to_owned()
        ]
    );
}

#[test]
fn capture_never_enters_the_guard_entry() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    materialise_settings_with(&path, &acme(), &[], true).unwrap();
    let doc = read_doc(&path);

    let pre = commands(&doc, "PreToolUse");
    assert_eq!(pre.len(), 6);
    assert!(
        pre.iter()
            .all(|c| c.starts_with("ivar guard --provider claude-code"))
    );
}

#[test]
fn turning_capture_off_removes_every_capture_entry_on_the_next_sync() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    materialise_settings_with(&path, &acme(), &[], true).unwrap();

    materialise_settings_with(&path, &acme(), &[], false).unwrap();

    let doc = read_doc(&path);
    for event in [
        "UserPromptSubmit",
        "PostToolUse",
        "PostToolUseFailure",
        "SessionEnd",
    ] {
        assert!(doc["hooks"].get(event).is_none(), "{event} should be gone");
    }
    assert_eq!(
        commands(&doc, "SessionStart"),
        vec!["ivar session env || true".to_owned(), BRIEF.to_owned()]
    );

    materialise_settings_with(&path, &acme(), &[], true).unwrap();
    assert!(commands(&read_doc(&path), "SessionEnd").contains(&CAPTURE.to_owned()));
}

#[test]
fn the_brief_runs_at_session_start_with_capture_off() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("settings.json");
    materialise_settings_with(&path, &acme(), &[], false).unwrap();
    let doc = read_doc(&path);

    assert!(commands(&doc, "SessionStart").contains(&BRIEF.to_owned()));
    assert!(
        !commands(&doc, "PreToolUse")
            .iter()
            .any(|c| c.contains("memory brief"))
    );
}
