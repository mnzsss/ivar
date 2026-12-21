#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use crate::domain::context::profile::Selection;
use crate::infra::fs;
use crate::test_support::utf8_temp_dir;

fn layout_with(contents: Option<&str>) -> (tempfile::TempDir, Layout) {
    let (guard, root) = utf8_temp_dir();
    fs::ensure_dir(&root.join(".ivar")).unwrap();
    let layout = Layout::at(root);
    if let Some(text) = contents {
        fs::write_atomic(&layout.local_overlay(), text.as_bytes()).unwrap();
    }
    (guard, layout)
}

#[test]
fn a_missing_file_is_an_empty_layer() {
    let (_guard, layout) = layout_with(None);
    assert_eq!(read(&layout).unwrap(), Layer::default());
}

#[test]
fn profiles_and_the_default_are_read() {
    let (_guard, layout) = layout_with(Some(
        r#"{"version":1,"context":{"default_profile":"lean","profiles":{"lean":{"skills":{"deny":["big"]}}}}}"#,
    ));
    let layer = read(&layout).unwrap();
    assert_eq!(layer.default.as_deref(), Some("lean"));
    assert_eq!(
        layer.profiles["lean"].skills,
        Some(Selection::Deny(vec!["big".to_owned()]))
    );
}

#[test]
fn an_unknown_key_a_newer_version_or_bad_json_blocks() {
    for text in [
        r#"{"context":{"profils":{}}}"#,
        r#"{"version":2}"#,
        r#"{"context":{"profiles":{"a":{"skills":{"allow":["x"],"deny":["y"]}}}}}"#,
    ] {
        let (_guard, layout) = layout_with(Some(text));
        let failure = read(&layout).unwrap_err();
        assert_eq!(failure.code, "context.local_overlay_invalid", "{text}");
    }
    let (_guard, layout) = layout_with(Some("{"));
    assert!(read(&layout).is_err());
}

#[test]
fn request_capture_defaults_to_off_and_chatgpt() {
    let (_guard, layout) = layout_with(None);
    assert_eq!(
        read_request_capture(&layout).unwrap(),
        RequestCaptureSetting::default()
    );
    let (_guard, layout) = layout_with(Some(r#"{"context":{"capture":{}}}"#));
    let setting = read_request_capture(&layout).unwrap();
    assert!(!setting.enabled);
    assert_eq!(setting.codex_upstream, CodexUpstream::Chatgpt);
}

#[test]
fn request_capture_is_read_and_leaves_the_profile_layer_alone() {
    let (_guard, layout) = layout_with(Some(
        r#"{"context":{"default_profile":"lean","capture":{"enabled":true,"codex_upstream":"api"}}}"#,
    ));
    let setting = read_request_capture(&layout).unwrap();
    assert!(setting.enabled);
    assert_eq!(setting.codex_upstream, CodexUpstream::Api);
    assert_eq!(read(&layout).unwrap().default.as_deref(), Some("lean"));
}

#[test]
fn an_unknown_capture_key_or_upstream_is_an_error() {
    for text in [
        r#"{"context":{"capture":{"enable":true}}}"#,
        r#"{"context":{"capture":{"enabled":"yes"}}}"#,
    ] {
        let (_guard, layout) = layout_with(Some(text));
        let failure = read_request_capture(&layout).unwrap_err();
        assert_eq!(failure.code, "context.local_overlay_invalid", "{text}");
    }
    let (_guard, layout) = layout_with(Some(
        r#"{"context":{"capture":{"codex_upstream":"azure"}}}"#,
    ));
    let failure = read_request_capture(&layout).unwrap_err();
    assert!(
        failure.what.contains("`chatgpt` or `api`"),
        "{}",
        failure.what
    );
}

#[test]
fn the_workflow_policy_is_read_and_leaves_the_profile_layer_alone() {
    let (_dir, layout) = layout_with(Some(
        r#"{"workflow":{"fallback_cooldown_seconds":60,"models":{"implementation":[
            {"provider":"codex","model":"sol","reasoning_effort":"xhigh"},
            {"provider":"claude-code","model":"sonnet"}]}}}"#,
    ));
    let policy = read_workflow(&layout).unwrap().unwrap();
    assert_eq!(policy.fallback_cooldown_seconds, Some(60));
    let chain = policy.models.implementation.unwrap();
    assert_eq!(chain[0].provider, "codex");
    assert_eq!(chain[1].model, "sonnet");
    assert!(read(&layout).unwrap().profiles.is_empty());
}

#[test]
fn a_missing_overlay_or_workflow_key_is_no_policy() {
    let (_dir, layout) = layout_with(None);
    assert!(read_workflow(&layout).unwrap().is_none());
    let (_dir, layout) = layout_with(Some(r#"{"context":{"default_profile":"lean"}}"#));
    assert!(read_workflow(&layout).unwrap().is_none());
}

#[test]
fn a_structurally_invalid_workflow_blocks() {
    for text in [
        r#"{"workflow":{"models":{"review":[]}}}"#,
        r#"{"workflow":{"models":{"plan":[{"provider":"codex"}]}}}"#,
        r#"{"workflow":{"models":{"plan":[{"provider":"codex","model":"sol","runner":"ssh"}]}}}"#,
        r#"{"workflow":{"models":{"plan":"codex"}}}"#,
        r#"{"workflow":{"cooldown":5}}"#,
    ] {
        let (_dir, layout) = layout_with(Some(text));
        let failure = read_workflow(&layout).unwrap_err();
        assert_eq!(failure.code, "context.local_overlay_invalid", "{text}");
    }
}
