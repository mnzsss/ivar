#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::test_support::utf8_temp_dir;

const NOW: u64 = 10_000_000;
const DAY: u64 = 24 * 60 * 60;

fn hall() -> (tempfile::TempDir, Layout) {
    let (dir, root) = utf8_temp_dir();
    (dir, Layout::at(root))
}

fn server(url: &str) -> McpServerDef {
    McpServerDef::new("linear", "http").url(url)
}

fn sample(outcome: HealthOutcome, at: u64) -> HealthSample {
    HealthSample {
        definition_digest: "d".to_owned(),
        login_id: Some("login".to_owned()),
        outcome,
        at,
    }
}

fn get(layout: &Layout, now: u64) -> Option<McpHealth> {
    read(layout, "linear", "d", Some("login"), now)
}

fn telemetry_off(layout: &Layout) {
    let manifest = serde_json::json!({
        "version": 2,
        "name": "acme",
        "integration": { "via": "local", "strategy": "squash" },
        "providers": { "available": ["claude-code"], "default": "claude-code" },
        "repos": [],
        "context": { "telemetry": false },
    });
    fs::write_text(&layout.manifest(), &manifest.to_string()).unwrap();
}

#[test]
fn the_digest_follows_the_destination_and_is_not_the_url() {
    let a = definition_digest(&server("https://a.test/mcp"));
    assert_eq!(a, definition_digest(&server("https://a.test/mcp")));
    assert_ne!(a, definition_digest(&server("https://b.test/mcp")));
    assert!(!a.contains("a.test"));
}

#[test]
fn a_recorded_outcome_reads_back_and_the_file_holds_only_the_summary() {
    let (_dir, layout) = hall();
    record(&layout, "linear", sample(HealthOutcome::Success, NOW - 5)).unwrap();

    let health = get(&layout, NOW).unwrap();
    assert_eq!(health.version, 1);
    assert_eq!(health.last_outcome, HealthOutcome::Success);
    assert_eq!(health.last_result_at, NOW - 5);
    assert_eq!(health.last_success_at, Some(NOW - 5));

    let path = layout
        .mcp_health_dir()
        .join(format!("{}.json", hash::text("linear")));
    let text = fs::read_text(&path).unwrap().unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "definition_digest",
            "last_outcome",
            "last_result_at",
            "last_success_at",
            "login_id",
            "version"
        ]
    );
    #[cfg(unix)]
    assert_eq!(fs::unix_mode(&path).unwrap().unwrap() & 0o777, 0o600);
}

#[test]
fn a_failure_keeps_the_last_success_and_an_older_sample_does_not_win() {
    let (_dir, layout) = hall();
    record(&layout, "linear", sample(HealthOutcome::Success, NOW - 20)).unwrap();
    record(&layout, "linear", sample(HealthOutcome::Failure, NOW - 10)).unwrap();
    let health = get(&layout, NOW).unwrap();
    assert_eq!(health.last_outcome, HealthOutcome::Failure);
    assert_eq!(health.last_success_at, Some(NOW - 20));

    record(&layout, "linear", sample(HealthOutcome::Success, NOW - 15)).unwrap();
    let health = get(&layout, NOW).unwrap();
    assert_eq!(health.last_outcome, HealthOutcome::Failure);
    assert_eq!(health.last_result_at, NOW - 10);
    assert_eq!(health.last_success_at, Some(NOW - 15).max(Some(NOW - 20)));
}

#[test]
fn another_definition_or_login_is_unknown_and_replaced_by_a_new_sample() {
    let (_dir, layout) = hall();
    record(&layout, "linear", sample(HealthOutcome::Success, NOW - 5)).unwrap();

    assert!(read(&layout, "linear", "other", Some("login"), NOW).is_none());
    assert!(read(&layout, "linear", "d", Some("again"), NOW).is_none());
    assert!(read(&layout, "linear", "d", None, NOW).is_none());

    let mut next = sample(HealthOutcome::Failure, NOW - 1);
    next.login_id = Some("again".to_owned());
    record(&layout, "linear", next).unwrap();
    let health = read(&layout, "linear", "d", Some("again"), NOW).unwrap();
    assert_eq!(health.last_success_at, None);
}

#[test]
fn a_summary_expires_after_thirty_days_and_an_old_success_is_dropped() {
    let (_dir, layout) = hall();
    record(
        &layout,
        "linear",
        sample(HealthOutcome::Success, NOW - 31 * DAY),
    )
    .unwrap();
    assert!(get(&layout, NOW).is_none());

    record(&layout, "linear", sample(HealthOutcome::Failure, NOW - DAY)).unwrap();
    let health = get(&layout, NOW).unwrap();
    assert_eq!(health.last_success_at, None);
    assert!(get(&layout, NOW + 30 * DAY).is_none());
}

#[test]
fn a_damaged_or_future_file_is_unknown() {
    let (_dir, layout) = hall();
    record(&layout, "linear", sample(HealthOutcome::Success, NOW + 100)).unwrap();
    assert!(get(&layout, NOW).is_none());

    let path = layout
        .mcp_health_dir()
        .join(format!("{}.json", hash::text("linear")));
    fs::write_text(&path, "{").unwrap();
    assert!(get(&layout, NOW).is_none());
}

#[test]
fn nothing_is_written_or_read_when_telemetry_is_off() {
    let (_dir, layout) = hall();
    record(&layout, "linear", sample(HealthOutcome::Success, NOW - 5)).unwrap();
    assert!(get(&layout, NOW).is_some());

    telemetry_off(&layout);
    assert!(get(&layout, NOW).is_none());
    let (_other, off) = hall();
    telemetry_off(&off);
    record(&off, "linear", sample(HealthOutcome::Success, NOW)).unwrap();
    assert!(!fs::exists(&off.mcp_health_dir()).unwrap());
}

#[test]
fn forgetting_one_server_or_all_clears_the_summary() {
    let (_dir, layout) = hall();
    record(&layout, "linear", sample(HealthOutcome::Success, NOW - 5)).unwrap();
    record(&layout, "other", sample(HealthOutcome::Success, NOW - 5)).unwrap();

    forget_server(&layout, "linear").unwrap();
    assert!(get(&layout, NOW).is_none());
    assert!(read(&layout, "other", "d", Some("login"), NOW).is_some());
    forget_server(&layout, "missing").unwrap();

    assert!(forget_all(&layout).unwrap());
    assert!(read(&layout, "other", "d", Some("login"), NOW).is_none());
    assert!(!forget_all(&layout).unwrap());
}
