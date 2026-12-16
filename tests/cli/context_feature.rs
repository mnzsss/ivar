//! `ivar context report --feature`: one Feature's tokens and cost, summed
//! from the logs of the sessions it is linked to.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::Value;

use crate::common::{hall_root, ivar};

const SESSION: &str = "00000000-0000-0000-0000-00000000000a";

fn write(path: &Utf8Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn command(root: &Utf8Path, logs: &Utf8Path, args: &[&str]) -> assert_cmd::Command {
    let mut command = ivar();
    command
        .current_dir(root)
        .env("HOME", root.parent().unwrap().join("home"))
        .env("CLAUDE_CONFIG_DIR", logs.join("claude"))
        .env("CODEX_HOME", logs.join("codex"))
        .env_remove("IVAR_SESSION_ID")
        .env_remove("IVAR_HALL_ROOT")
        .args(args);
    command
}

fn report(root: &Utf8Path, logs: &Utf8Path) -> Value {
    let assert = command(
        root,
        logs,
        &["--json", "context", "report", "--feature", "checkout"],
    )
    .assert()
    .code(0);
    serde_json::from_slice(&assert.get_output().stdout).expect("valid json")
}

/// A hall with feature `checkout`, a session bound to it and one Claude Code
/// log for the native session `native-1`.
fn hall() -> (tempfile::TempDir, Utf8PathBuf, Utf8PathBuf) {
    let (guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    ivar()
        .current_dir(&root)
        .args(["feature", "create", "checkout"])
        .assert()
        .success();
    let view = root.join(format!(".ivar/features/checkout/sessions/{SESSION}"));
    write(
        &view.join("state.json"),
        r#"{"version":1,"feature":"checkout","provider":"claude-code","started_at":"2026-12-01T00:00:00Z"}"#,
    );
    let logs = root.parent().unwrap().join("logs");
    let line = r#"{"type":"assistant","requestId":"r1","message":{"model":"claude-sonnet-5-5","content":[{"type":"text","text":"SECRET-OUTPUT"}],"usage":{"input_tokens":120,"output_tokens":9}}}"#;
    write(
        &logs.join("claude/projects/p/native-1.jsonl"),
        &format!("{line}\n"),
    );
    (guard, root, logs)
}

fn observe(root: &Utf8Path, session: &str, native: &str, feature: &str) {
    let conn = rusqlite::Connection::open(root.join(".ivar/memory.db").as_std_path()).unwrap();
    conn.execute(
        "INSERT INTO observations
           (event_id, source_event, occurred_at, session_id, native_session_id, provider,
            ivar_version, feature, importance, body)
         VALUES (?1, 'session.prompted', '2026-12-01T00:00:00Z', ?2, ?3, 'claude-code', '0', ?4, 1, 'SECRET-BODY')",
        rusqlite::params![format!("{session}-{native}-{feature}"), session, native, feature],
    )
    .unwrap();
}

#[test]
fn the_feature_report_sums_the_linked_logs_and_lists_a_name_only_session() {
    let (_guard, root, logs) = hall();
    write(&logs.join("claude/projects/p/stray.jsonl"), "{}\n");
    // Creates the database the observations go into.
    report(&root, &logs);
    observe(&root, SESSION, "native-1", "checkout");
    observe(
        &root,
        "00000000-0000-0000-0000-00000000000f",
        "stray",
        "checkout",
    );

    let value = report(&root, &logs);

    assert_eq!(value["schema"], "ivar.context.feature/1");
    assert_eq!(value["feature"], "checkout");
    assert_eq!(value["total"]["input"], 120);
    assert_eq!(value["total"]["output"], 9);
    assert_eq!(value["total"]["requests"], 1);
    assert_eq!(value["total"]["cost_source"], "pricing");
    assert_eq!(value["coverage"]["state"], "complete");
    assert_eq!(value["sessions"][0]["session"], SESSION);
    assert_eq!(value["sessions"][0]["usage"]["input"], 120);
    assert_eq!(value["unattributed"][0]["native_session"], "stray");
    assert!(!value.to_string().contains("SECRET"));

    let human = command(
        &root,
        &logs,
        &["context", "report", "--feature", "checkout"],
    )
    .assert()
    .code(0);
    let text = String::from_utf8_lossy(&human.get_output().stdout).into_owned();
    assert!(text.contains("total:"), "{text}");
}

#[test]
fn a_linked_session_without_a_log_is_unknown_not_zero() {
    let (_guard, root, logs) = hall();
    report(&root, &logs);
    observe(&root, SESSION, "missing-native", "checkout");

    let value = report(&root, &logs);

    assert_eq!(value["total"]["input"], "unknown");
    assert_eq!(value["total"]["cost_usd"], Value::Null);
    assert_eq!(value["total"]["cost_source"], "unknown");
    assert_eq!(value["coverage"]["state"], "none");
}

#[test]
fn disabled_telemetry_is_reported_and_nothing_is_imported() {
    let (_guard, root, logs) = hall();
    report(&root, &logs);
    observe(&root, SESSION, "native-1", "checkout");
    let path = root.join("ivar.json");
    let mut manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest["context"] = serde_json::json!({ "telemetry": false });
    std::fs::write(&path, manifest.to_string()).unwrap();

    let value = report(&root, &logs);

    assert_eq!(value["telemetry"], "disabled");
    assert_eq!(value["coverage"]["state"], "disabled");
    let conn = rusqlite::Connection::open(root.join(".ivar/memory.db").as_std_path()).unwrap();
    let stored: i64 = conn
        .query_row("SELECT COUNT(*) FROM context_session_totals", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(stored, 0);
}

#[test]
fn the_feature_flag_excludes_a_session_and_list_and_needs_a_real_feature() {
    let (_guard, root, logs) = hall();
    for extra in [["some-session"].as_slice(), ["--list"].as_slice()] {
        let mut args = vec!["context", "report", "--feature", "checkout"];
        args.extend(extra);
        command(&root, &logs, &args).assert().code(2);
    }
    command(&root, &logs, &["context", "report", "--feature", "nowhere"])
        .assert()
        .failure();
}

fn observe_event(root: &Utf8Path, event: &str, session: &str, native: &str, feature: &str) {
    let conn = rusqlite::Connection::open(root.join(".ivar/memory.db").as_std_path()).unwrap();
    conn.execute(
        "INSERT INTO observations
           (event_id, source_event, occurred_at, session_id, native_session_id, provider,
            ivar_version, feature, importance, body)
         VALUES (?1, ?2, '2026-12-01T00:00:00Z', ?3, ?4, 'claude-code', '0', ?5, 1, 'SECRET-BODY')",
        rusqlite::params![
            format!("{event}-{session}-{native}-{}", rand_id()),
            event,
            session,
            native,
            feature
        ],
    )
    .unwrap();
}

fn rand_id() -> u128 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    u128::from(NEXT.fetch_add(1, Ordering::Relaxed))
}

#[test]
fn a_session_report_carries_its_outcome_counts_without_content() {
    let (_guard, root, logs) = hall();
    report(&root, &logs);
    observe(&root, SESSION, "native-1", "checkout");
    observe_event(&root, "session.prompted", SESSION, "native-1", "checkout");
    observe_event(&root, "guard.denied", SESSION, "", "checkout");
    observe_event(&root, "delivery.refused", SESSION, "", "checkout");
    observe_event(&root, "delivery.refused", SESSION, "", "checkout");
    observe_event(&root, "delivery.merged", SESSION, "", "checkout");
    observe_event(&root, "session.prompted", "", "other-native", "other");

    let assert = command(&root, &logs, &["--json", "context", "report", "native-1"])
        .assert()
        .code(0);
    let value: Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();

    assert_eq!(value["schema"], "ivar.context.report/2");
    let outcomes = &value["sessions"][0]["outcomes"];
    assert_eq!(outcomes["prompts"], 2);
    assert_eq!(outcomes["guard_denied"], 1);
    assert_eq!(outcomes["delivery"]["delivery.refused"], 2);
    assert_eq!(outcomes["delivery"]["delivery.merged"], 1);
    assert!(!value.to_string().contains("SECRET"));

    let feature = report(&root, &logs);
    assert_eq!(feature["outcomes"]["guard_denied"], 1);
    assert_eq!(feature["outcomes"]["delivery"]["delivery.refused"], 2);
}

#[test]
fn the_list_total_sums_priced_sessions_and_counts_the_unpriced_ones() {
    let (_guard, root, logs) = hall();
    let unpriced = r#"{"type":"assistant","requestId":"r9","message":{"model":"gpt-unpriced","content":[],"usage":{"input_tokens":50,"output_tokens":5}}}"#;
    write(
        &logs.join("claude/projects/p/native-2.jsonl"),
        &format!("{unpriced}\n"),
    );
    report(&root, &logs);
    observe(&root, SESSION, "native-1", "checkout");
    observe(&root, "", "native-2", "checkout");
    for native in ["native-1", "native-2"] {
        command(&root, &logs, &["context", "report", native])
            .assert()
            .code(0);
    }

    let assert = command(&root, &logs, &["--json", "context", "report", "--list"])
        .assert()
        .code(0);
    let value: Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    let total = &value["list"]["total"];

    assert_eq!(total["requests"], 2);
    assert!(total["cost_usd"].as_f64().unwrap() > 0.0, "{total}");
    assert_eq!(total["cost_unpriced_sessions"], 1);
}

#[test]
fn the_first_request_is_split_with_hook_output_and_the_rest_is_harness_system() {
    let (_guard, root, logs) = hall();
    let hook = r#"{"type":"attachment","attachment":{"type":"hook_success","hookName":"SessionStart:startup","content":"HOOK-SECRET Remember the release checklist before you edit anything in this repository, and read the changelog first."}}"#;
    let line = r#"{"type":"assistant","requestId":"r1","message":{"model":"claude-sonnet-5-5","content":[],"usage":{"input_tokens":120,"output_tokens":9}}}"#;
    write(
        &logs.join("claude/projects/p/native-1.jsonl"),
        &format!("{hook}\n{line}\n"),
    );
    report(&root, &logs);
    observe(&root, SESSION, "native-1", "checkout");

    let assert = command(&root, &logs, &["--json", "context", "report", "native-1"])
        .assert()
        .code(0);
    let value: Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    let split = &value["sessions"][0]["first_request"];

    assert_eq!(split["observed"], 120);
    assert_eq!(split["classes"][0]["class"], "hook_output");
    assert_eq!(split["classes"][0]["source"], "transcript");
    let hook_max = split["classes"][0]["tokens"]["max"].as_u64().unwrap();
    assert!(hook_max > 0 && hook_max < 120, "{split}");
    assert_eq!(split["harness_system"]["min"], 120 - hook_max);
    assert!(!value.to_string().contains("HOOK-SECRET"));
}
