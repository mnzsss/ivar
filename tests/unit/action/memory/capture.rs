#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::action::memory::hall_sync::TEST_IVAR_PROGRAM;
use crate::domain::provider::Provider;
use crate::store::layout::Layout;

fn env_in(root: &camino::Utf8Path) -> CaptureEnv {
    CaptureEnv {
        hall: Some(root.to_path_buf()),
        session_id: Some("sess-1".to_owned()),
        provider: None,
        feature: Some("login".to_owned()),
        session_path: Some(root.join(".ivar/features/login/sessions/sess-1")),
    }
}

fn spooled(layout: &Layout, key: &str) -> Vec<serde_json::Value> {
    std::fs::read_to_string(layout.memory_spool_dir().join(format!("{key}.jsonl")))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn a_prompt_is_spooled_sanitized_with_attribution_and_never_touches_sqlite() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root.clone());
    let payload = r#"{"hook_event_name":"UserPromptSubmit","session_id":"native-1","prompt":"use ghp_0123456789abcdefghijklmnopqrstuvwxyzAB please"}"#;

    capture(Provider::ClaudeCode, payload, &env_in(&root));

    let lines = spooled(&layout, "sess-1");
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["source_event"], "session.prompted");
    assert_eq!(lines[0]["session_id"], "sess-1");
    assert_eq!(lines[0]["native_session_id"], "native-1");
    assert_eq!(lines[0]["feature"], "login");
    assert_eq!(lines[0]["provider"], "claude-code");
    assert_eq!(lines[0]["origin"], "user");
    assert_eq!(lines[0]["importance"], 5);
    assert!(!lines[0]["body"].as_str().unwrap().contains("ghp_"));
    assert!(
        !layout.memory_db().exists(),
        "capture must never open the database"
    );
}

#[test]
fn a_session_opened_outside_ivar_is_keyed_by_the_native_id_with_empty_feature_and_repo() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root.clone());
    let env = CaptureEnv {
        hall: Some(root.clone()),
        session_id: None,
        provider: None,
        feature: None,
        session_path: None,
    };

    capture(
        Provider::ClaudeCode,
        r#"{"hook_event_name":"SessionStart","session_id":"native-9","cwd":"/anywhere"}"#,
        &env,
    );

    let lines = spooled(&layout, "native-9");
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["session_id"], "");
    assert_eq!(lines[0]["feature"], "");
    assert_eq!(lines[0]["repo"], "");
}

#[test]
fn repo_and_parent_feature_come_from_the_view_dir_and_the_feature_state() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root.clone());
    let feature_dir = root.join(".ivar/features/login");
    std::fs::create_dir_all(&feature_dir).unwrap();
    std::fs::write(
        feature_dir.join("feature.json"),
        r#"{"name":"login","parent":"auth","version":3}"#,
    )
    .unwrap();
    let view = env_in(&root).session_path.unwrap();
    let payload = format!(
        r#"{{"hook_event_name":"SessionStart","session_id":"n","cwd":"{}"}}"#,
        view.join("ivar/src")
    );

    capture(Provider::ClaudeCode, &payload, &env_in(&root));

    let lines = spooled(&layout, "sess-1");
    assert_eq!(lines[0]["repo"], "ivar");
    assert_eq!(lines[0]["parent_feature"], "auth");
}

#[test]
fn t3_sessions_record_the_provider_the_session_env_names() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root.clone());
    let mut env = env_in(&root);
    env.provider = Some("t3".to_owned());

    capture(
        Provider::ClaudeCode,
        r#"{"hook_event_name":"SessionStart","session_id":"n"}"#,
        &env,
    );

    assert_eq!(spooled(&layout, "sess-1")[0]["provider"], "t3");
}

#[test]
fn values_in_the_hall_env_file_are_redacted_from_the_spool() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root.clone());
    std::fs::write(root.join(".env"), "DB_PASSWORD=hunter2-hunter2\nSHORT=ab\n").unwrap();
    let payload = r#"{"hook_event_name":"UserPromptSubmit","session_id":"n","prompt":"the password is hunter2-hunter2 and ab"}"#;

    capture(Provider::ClaudeCode, payload, &env_in(&root));

    let body = spooled(&layout, "sess-1")[0]["body"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(!body.contains("hunter2"), "{body}");
    assert!(
        body.contains("ab"),
        "values under 6 characters are not redacted: {body}"
    );
}

#[test]
fn a_tool_call_larger_than_the_body_limit_is_spooled_as_valid_json() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root.clone());
    let payload = serde_json::json!({
        "hook_event_name": "PostToolUse",
        "session_id": "n",
        "tool_name": "Edit",
        "tool_input": {"command": "echo ".to_owned() + &"a".repeat(9000)},
        "tool_response": "b".repeat(9000),
    })
    .to_string();

    capture(Provider::ClaudeCode, &payload, &env_in(&root));

    let body = spooled(&layout, "sess-1")[0]["body"]
        .as_str()
        .unwrap()
        .to_owned();
    let value: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(value.is_object(), "{body}");
    assert_eq!(value["truncated"], true, "{body}");
    assert_eq!(value["truncated"], true);
    assert_eq!(value["tool"], "Edit");
    assert!(body.len() <= crate::domain::sanitize::SanitizeContext::DEFAULT_BODY_LIMIT);
}

#[test]
fn a_missing_hall_or_a_bad_payload_leaves_nothing_behind() {
    let env = CaptureEnv {
        hall: None,
        session_id: None,
        provider: None,
        feature: None,
        session_path: None,
    };
    capture(Provider::ClaudeCode, "not json", &env);
    capture(
        Provider::ClaudeCode,
        r#"{"hook_event_name":"SessionStart","session_id":"n"}"#,
        &env,
    );
}

#[test]
fn a_bad_payload_creates_no_spool_even_inside_a_hall() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root.clone());

    capture(Provider::ClaudeCode, "not json", &env_in(&root));
    capture(
        Provider::ClaudeCode,
        r#"{"hook_event_name":"Stop","session_id":"n"}"#,
        &env_in(&root),
    );

    assert!(!layout.memory_spool_dir().exists());
}

// -- the end of a session without a feature starts a hall sync ----------------

const SESSION_END: &str =
    r#"{"hook_event_name":"SessionEnd","session_id":"native-1","reason":"other"}"#;

fn discovery_env(root: &camino::Utf8Path) -> CaptureEnv {
    CaptureEnv {
        feature: None,
        session_path: Some(root.join(".ivar/sessions/sess-1")),
        ..env_in(root)
    }
}

/// Make `ivar` a script that waits for `gate` to exist, then records its
/// arguments and its directory in `marker`; returns the guard that undoes it.
/// The gate gives up after ten seconds, so a capture that waited for its
/// child still ends, and fails on the marker instead of hanging.
fn fake_ivar(marker: &camino::Utf8Path, gate: &camino::Utf8Path) -> crate::infra::proc::Redirect {
    let script = format!(
        "for _ in $(seq 200); do [ -f '{gate}' ] && break; sleep 0.05; done; \
         echo \"$@ in $(pwd)\" > '{marker}'; echo logged"
    );
    crate::infra::proc::redirect_on_this_thread(
        TEST_IVAR_PROGRAM,
        crate::infra::proc::Command::new("sh").args(["-c", &script, "ivar"]),
    )
}

fn wait_for(path: &camino::Utf8Path, wanted: impl Fn(&str) -> bool) -> String {
    for _ in 0..200 {
        if let Ok(text) = std::fs::read_to_string(path)
            && wanted(&text)
        {
            return text;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("{path} never appeared");
}

#[test]
fn a_session_end_without_a_feature_starts_a_detached_hall_sync_and_returns() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root.clone());
    let marker = root.join("marker.txt");
    let gate = root.join("gate");
    let _ivar = fake_ivar(&marker, &gate);

    capture(Provider::ClaudeCode, SESSION_END, &discovery_env(&root));

    assert!(!marker.exists(), "capture must not wait for the sync");
    std::fs::write(&gate, "").unwrap();
    let ran = wait_for(&marker, |text| text.ends_with('\n'));
    assert_eq!(
        ran.trim()
            .strip_prefix("hall sync in ")
            .map(std::fs::canonicalize)
            .unwrap()
            .unwrap(),
        std::fs::canonicalize(&root).unwrap(),
        "the sync runs in the hall"
    );
    assert_eq!(
        wait_for(&layout.hall_sync_log(), |text| text.ends_with('\n')),
        "logged\n"
    );
    assert_eq!(
        spooled(&layout, "sess-1")[0]["source_event"],
        "session.ended",
        "the end is still captured"
    );
}

// `detach_to_log` creates the sync log before it spawns: a log missing once
// `capture` returns proves capture started no sync, with no wait.

#[test]
fn a_session_end_with_a_feature_starts_nothing() {
    let (_guard, root) = crate::test_support::seeded_hall();

    capture(Provider::ClaudeCode, SESSION_END, &env_in(&root));

    assert!(!Layout::at(root).hall_sync_log().exists());
}

#[test]
fn other_events_without_a_feature_start_nothing() {
    let (_guard, root) = crate::test_support::seeded_hall();

    capture(
        Provider::ClaudeCode,
        r#"{"hook_event_name":"UserPromptSubmit","session_id":"native-1","prompt":"hi"}"#,
        &discovery_env(&root),
    );

    assert!(!Layout::at(root).hall_sync_log().exists());
}

#[test]
fn auto_commit_off_starts_no_sync() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let manifest_path = root.join("ivar.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap();
    manifest["auto_commit"] = serde_json::json!(false);
    std::fs::write(&manifest_path, manifest.to_string()).unwrap();

    capture(Provider::ClaudeCode, SESSION_END, &discovery_env(&root));

    let layout = Layout::at(root);
    assert!(!layout.hall_sync_log().exists());
    assert_eq!(
        spooled(&layout, "sess-1").len(),
        1,
        "the end is still captured"
    );
}

#[test]
fn a_sync_that_cannot_be_started_never_fails_the_capture() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root.clone());
    // No fake: the program is not there to run.

    capture(Provider::ClaudeCode, SESSION_END, &discovery_env(&root));

    assert_eq!(spooled(&layout, "sess-1").len(), 1);
}

#[test]
fn a_cwd_in_a_session_view_dir_resolves_the_session_without_the_variable() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root.clone());
    let id = crate::domain::name::SessionId::new("6f0c9d5f-0000-4000-8000-00000000000a").unwrap();
    let view = crate::test_support::graph_session_view(&root, &id);
    let env = CaptureEnv {
        hall: Some(root.clone()),
        ..CaptureEnv::default()
    };
    let payload = format!(
        r#"{{"hook_event_name":"UserPromptSubmit","session_id":"native-3","cwd":"{view}","prompt":"hello there"}}"#
    );

    capture(Provider::ClaudeCode, &payload, &env);

    let lines = spooled(&layout, id.as_str());
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["session_id"], id.as_str());
    assert_eq!(lines[0]["native_session_id"], "native-3");
}

#[test]
fn a_session_of_another_hall_is_never_used() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let (_other_guard, other_root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root.clone());
    let id = crate::domain::name::SessionId::new("6f0c9d5f-0000-4000-8000-00000000000b").unwrap();
    let their_view = crate::test_support::graph_session_view(&other_root, &id);
    let env = CaptureEnv {
        hall: Some(root.clone()),
        ..CaptureEnv::default()
    };
    let payload = format!(
        r#"{{"hook_event_name":"UserPromptSubmit","session_id":"native-4","cwd":"{their_view}","prompt":"hello there"}}"#
    );

    capture(Provider::ClaudeCode, &payload, &env);

    let lines = spooled(&layout, "native-4");
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["session_id"], "");
}

#[test]
fn a_cwd_at_the_hall_root_records_no_session() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root.clone());
    let env = CaptureEnv {
        hall: Some(root.clone()),
        ..CaptureEnv::default()
    };
    let payload = format!(
        r#"{{"hook_event_name":"UserPromptSubmit","session_id":"native-5","cwd":"{root}","prompt":"hello there"}}"#
    );

    capture(Provider::ClaudeCode, &payload, &env);

    let lines = spooled(&layout, "native-5");
    assert_eq!(lines[0]["session_id"], "");
    assert_eq!(lines[0]["feature"], "");
}

#[test]
fn only_an_unbound_session_start_asks_for_a_native_snapshot() {
    assert!(wants_native_snapshot(&CaptureKind::Started, None));
    assert!(!wants_native_snapshot(
        &CaptureKind::Started,
        Some("ivar-session")
    ));
    assert!(!wants_native_snapshot(
        &CaptureKind::Prompted {
            text: String::new()
        },
        None
    ));
}

#[test]
fn unbound_session_start_detaches_native_snapshot() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root.clone());
    let marker = root.join("marker");
    let gate = root.join("gate");
    let _ivar = fake_ivar(&marker, &gate);
    let env = CaptureEnv {
        hall: Some(root.clone()),
        ..CaptureEnv::default()
    };
    capture(
        Provider::ClaudeCode,
        r#"{"hook_event_name":"SessionStart","session_id":"native-1"}"#,
        &env,
    );
    assert!(!marker.exists());
    assert!(!layout.memory_db().exists());
    std::fs::write(&gate, "").unwrap();
    let ran = wait_for(&marker, |text| text.ends_with('\n'));
    assert!(ran.starts_with("context snapshot --native claude-code:native-1 in "));
}
