//! Unit tests for the hall capture proxy command.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use crate::store::capture_proxy_state::{self, ProxyState};
use crate::test_support::seeded_hall;

fn write(path: &camino::Utf8Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn enable_local_capture(layout: &Layout) {
    write(
        &layout.local_overlay(),
        r#"{"context":{"capture":{"enabled":true}}}"#,
    );
}

fn state(base_url: &str, pid: u32) -> ProxyState {
    ProxyState {
        proxy_id: "0b6c9c1e-3b1f-4c9b-9d6e-1f2a3b4c5d6e".to_owned(),
        pid,
        pid_start: None,
        port: 4242,
        base_url: base_url.to_owned(),
        started_at: "2026-12-14T00:00:00Z".to_owned(),
    }
}

#[test]
fn on_is_refused_without_the_local_opt_in_and_writes_nothing() {
    let (_g, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let err = on(&layout).unwrap_err();
    assert_eq!(err.code, "context.capture_not_enabled");
    assert!(!root.join(".claude/settings.local.json").exists());
    assert!(capture_proxy_state::read(&layout).unwrap().is_none());
}

#[test]
fn on_is_refused_when_a_base_url_is_already_set() {
    let (_g, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    enable_local_capture(&layout);
    write(
        &root.join(".claude/settings.local.json"),
        r#"{"env":{"ANTHROPIC_BASE_URL":"http://gateway"},"permissions":{}}"#,
    );
    assert_eq!(
        on(&layout).unwrap_err().code,
        "context.capture_base_url_set"
    );
}

#[test]
fn off_removes_only_its_own_value_and_keeps_other_keys() {
    let (_g, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let url = "http://127.0.0.1:4242/abc";
    capture_proxy_state::write(&layout, &state(url, u32::MAX)).unwrap();
    write(
        &root.join(".claude/settings.local.json"),
        &format!(
            r#"{{"env":{{"ANTHROPIC_BASE_URL":"{url}","KEEP":"1"}},"permissions":{{"allow":[]}}}}"#
        ),
    );

    let report = off(&layout).unwrap().value;

    let settings: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join(".claude/settings.local.json")).unwrap(),
    )
    .unwrap();
    assert!(settings["env"].get("ANTHROPIC_BASE_URL").is_none());
    assert_eq!(settings["env"]["KEEP"], "1");
    assert!(settings.get("permissions").is_some());
    assert!(capture_proxy_state::read(&layout).unwrap().is_none());
    assert!(!serde_json::to_string(&report).unwrap().contains("abc"));
}

#[test]
fn off_leaves_a_value_the_user_changed() {
    let (_g, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    capture_proxy_state::write(&layout, &state("http://127.0.0.1:4242/abc", u32::MAX)).unwrap();
    write(
        &root.join(".claude/settings.local.json"),
        r#"{"env":{"ANTHROPIC_BASE_URL":"http://mine"}}"#,
    );
    let report = off(&layout).unwrap();
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.code == "context.capture_base_url_changed")
    );
    assert_eq!(
        settings_base_url(&layout).unwrap().as_deref(),
        Some("http://mine")
    );
}

#[test]
fn status_reads_down_for_a_dead_pid_and_redacts_the_token() {
    let (_g, root) = seeded_hall();
    let layout = Layout::at(root);
    capture_proxy_state::write(&layout, &state("http://127.0.0.1:4242/secret", u32::MAX)).unwrap();
    let report = status(&layout).unwrap().value;
    assert_eq!(report.state, "down");
    assert_eq!(
        report.base_url.as_deref(),
        Some("http://127.0.0.1:4242/<redacted>")
    );
}
