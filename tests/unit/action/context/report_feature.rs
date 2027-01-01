//! Unit tests for the per-feature usage report.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::float_cmp)]

use camino::{Utf8Path, Utf8PathBuf};

use super::*;
use crate::action::context::report::Count;
use crate::action::read_manifest;
use crate::domain::feature::{Feature, RunBaseline, RunId, RunReceipt};
use crate::domain::name::{BranchName, SessionId};
use crate::domain::session::SessionState;
use crate::infra::fs;
use crate::test_support::{hall_root, seeded_hall};

const A: &str = "00000000-0000-0000-0000-00000000000a";
const B: &str = "00000000-0000-0000-0000-00000000000b";
const C: &str = "00000000-0000-0000-0000-00000000000c";

fn write(path: &Utf8Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn roots(base: &Utf8Path) -> Roots {
    Roots {
        claude_projects: Some(base.join("claude")),
        codex_sessions: Some(base.join("codex")),
        home: None,
    }
}

fn claude_log(base: &Utf8Path, id: &str, input: u64) {
    let line = format!(
        r#"{{"type":"assistant","requestId":"r-{id}","message":{{"model":"claude-sonnet-5-5","content":[],"usage":{{"input_tokens":{input},"output_tokens":3}}}}}}"#
    );
    write(
        &base.join(format!("claude/project/{id}.jsonl")),
        &format!("{line}\n"),
    );
}

fn codex_rollout(base: &Utf8Path, id: &str, source: &str, input: u64) {
    let meta = format!(
        r#"{{"type":"session_meta","payload":{{"id":"{id}","source":{source},"cli_version":"0.177.3"}}}}"#
    );
    let usage = format!(
        r#"{{"type":"token_usage_record","payload":{{"response_id":"r-{id}","model":"gpt-x","usage":{{"input_tokens":{input},"cached_input_tokens":0,"output_tokens":1}}}}}}"#
    );
    write(
        &base.join(format!(
            "codex/2026/12/12/rollout-2026-12-12T10-00-00-{id}.jsonl"
        )),
        &format!("{meta}\n{usage}\n"),
    );
}

struct Hall {
    _guard: tempfile::TempDir,
    root: Utf8PathBuf,
    layout: Layout,
    feature: FeatureName,
}

fn hall() -> Hall {
    let (guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let feature = FeatureName::new("checkout").unwrap();
    Feature::new(feature.clone(), BranchName::new("checkout").unwrap())
        .write(&layout)
        .unwrap();
    Hall {
        _guard: guard,
        root,
        layout,
        feature,
    }
}

impl Hall {
    fn run(&self, run: &str, coordinator: &str) {
        RunReceipt::start(
            RunId::new(run).unwrap(),
            self.feature.clone(),
            "plans/checkout/plan.md",
            "fingerprint",
            RunBaseline::default(),
            SessionId::new(coordinator).unwrap(),
            Provider::ClaudeCode,
            None,
            "2026-01-01T00:00:00Z",
        )
        .write(&self.layout)
        .unwrap();
    }

    fn bound_session(&self, id: &str, feature: Option<&FeatureName>) {
        let dir = self.layout.feature_sessions_dir(&self.feature).join(id);
        fs::ensure_dir(&dir).unwrap();
        let mut state = SessionState::new(Provider::ClaudeCode, "2026-01-01T00:00:00Z");
        if let Some(feature) = feature {
            state.bind(feature.clone(), "2026-01-01T00:00:00Z");
        }
        state.write(&dir).unwrap();
    }

    fn observe(&self, session: &str, native: &str, provider: &str, feature: &str) {
        let db = MemoryDb::open(self.layout.memory_db().as_std_path()).unwrap();
        db.conn()
            .execute(
                "INSERT INTO observations
                   (event_id, source_event, occurred_at, session_id, native_session_id, provider,
                    ivar_version, feature, importance, body)
                 VALUES (?1, 'session.prompted', '2026-01-01T00:00:00Z', ?2, ?3, ?4, '0', ?5, 1,
                         'SECRET-BODY')",
                rusqlite::params![
                    format!("e-{session}-{native}-{provider}-{feature}"),
                    session,
                    native,
                    provider,
                    feature
                ],
            )
            .unwrap();
    }

    fn report(&self, logs: &Utf8Path) -> FeatureUsageReport {
        let manifest = read_manifest(&self.layout).unwrap();
        feature_report_with(&self.layout, &manifest, &self.feature, &roots(logs)).unwrap()
    }
}

fn session<'a>(r: &'a FeatureUsageReport, id: &str) -> &'a FeatureSession {
    r.sessions.iter().find(|s| s.session == id).unwrap()
}

#[test]
fn the_total_is_the_sum_of_the_sessions_and_a_native_session_counts_once() {
    let h = hall();
    let (_l, logs) = hall_root();
    h.run("00000000-0000-0000-0000-000000000001", A);
    h.bound_session(B, Some(&h.feature));
    claude_log(&logs, "n1", 100);
    claude_log(&logs, "n2", 40);
    // One session switched provider; a second session resumed the same native one.
    h.observe(A, "n1", "claude-code", "checkout");
    h.observe(A, "n2", "t3", "checkout");
    h.observe(B, "n1", "claude-code", "checkout");

    let r = h.report(&logs);

    assert_eq!(r.sessions.len(), 2);
    assert_eq!(r.total.input, Count(Some(140)));
    assert_eq!(r.total.output, Count(Some(6)));
    assert_eq!(r.total.requests, Count(Some(2)));
    let per_session: u64 = r.sessions.iter().map(|s| s.usage.input.0.unwrap()).sum();
    assert_eq!(per_session, 140);
    assert_eq!(session(&r, B).state, "shared");
    assert_eq!(r.coverage.state, "complete");
    assert_eq!(r.total.cost_source, "pricing");
    assert!(r.total.cost_usd.unwrap() > 0.0);
    assert_eq!(r.schema, "ivar.context.feature/1");
}

#[test]
fn a_codex_subagent_counts_once_through_its_parent() {
    let h = hall();
    let (_l, logs) = hall_root();
    h.run("00000000-0000-0000-0000-000000000001", A);
    codex_rollout(&logs, "parent", r#""vscode""#, 100);
    let spawned = r#"{"subagent":{"thread_spawn":{"parent_thread_id":"parent","depth":1}}}"#;
    codex_rollout(&logs, "child", spawned, 20);
    h.observe(A, "parent", "codex", "checkout");
    h.observe(A, "child", "codex", "checkout");

    let r = h.report(&logs);

    assert_eq!(r.total.input, Count(Some(120)));
    assert_eq!(r.total.requests, Count(Some(2)));
    assert_eq!(r.coverage.state, "complete");
    let states: Vec<_> = session(&r, A)
        .native_sessions
        .iter()
        .map(|n| n.state)
        .collect();
    assert_eq!(states, ["subagent", "counted"]);
}

#[test]
fn a_session_with_use_but_no_log_is_unknown_never_zero() {
    let h = hall();
    let (_l, logs) = hall_root();
    h.run("00000000-0000-0000-0000-000000000001", A);
    h.bound_session(B, Some(&h.feature));
    claude_log(&logs, "n1", 100);
    h.observe(A, "n1", "claude-code", "checkout");
    h.observe(B, "gone", "claude-code", "checkout");

    let r = h.report(&logs);

    assert_eq!(session(&r, B).state, "unknown");
    assert_eq!(session(&r, B).usage.input, Count(None));
    assert_eq!(r.total.input, Count(None));
    assert_eq!(r.total.cost_usd, None);
    assert_eq!(r.total.cost_source, "unknown");
    assert_eq!(r.total.coverage.input, Level::Partial);
    assert_eq!(r.coverage.state, "partial");
    // The session with a log keeps its own value.
    assert_eq!(session(&r, A).usage.input, Count(Some(100)));
}

#[test]
fn an_unreadable_origin_has_coverage_and_no_invented_value() {
    let h = hall();
    let (_l, logs) = hall_root();
    h.run("00000000-0000-0000-0000-000000000001", A);
    h.observe(A, "o1", "opencode", "checkout");
    h.observe(A, "x1", "", "checkout");

    let r = h.report(&logs);

    let states: Vec<_> = session(&r, A)
        .native_sessions
        .iter()
        .map(|n| n.state)
        .collect();
    assert_eq!(states, ["unsupported", "unknown_origin"]);
    assert_eq!(r.total.requests, Count(None));
    assert_eq!(r.coverage.state, "none");
}

#[test]
fn a_session_that_never_ran_adds_zero() {
    let h = hall();
    let (_l, logs) = hall_root();
    h.run("00000000-0000-0000-0000-000000000001", A);

    let r = h.report(&logs);

    assert_eq!(session(&r, A).state, "empty");
    assert_eq!(r.total.input, Count(Some(0)));
    assert_eq!(r.total.cost_usd, Some(0.0));
    assert_eq!(r.coverage.state, "complete");
}

#[test]
fn only_sessions_linked_by_id_count_and_a_name_alone_is_unattributed() {
    let h = hall();
    let (_l, logs) = hall_root();
    h.run("00000000-0000-0000-0000-000000000001", A);
    // A directory whose own record is bound elsewhere, or to nothing, is no link.
    h.bound_session(B, None);
    claude_log(&logs, "n1", 100);
    claude_log(&logs, "stray", 999);
    h.observe(A, "n1", "claude-code", "checkout");
    h.observe(C, "stray", "claude-code", "checkout");
    h.observe(B, "other", "claude-code", "checkout-child");

    let r = h.report(&logs);

    assert_eq!(
        r.sessions
            .iter()
            .map(|s| &s.session[..])
            .collect::<Vec<_>>(),
        [A]
    );
    assert_eq!(r.total.input, Count(Some(100)));
    assert_eq!(r.unattributed.len(), 1);
    assert_eq!(r.unattributed[0].session, C);
    let stored: i64 = MemoryDb::open(h.layout.memory_db().as_std_path())
        .unwrap()
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM context_session_totals WHERE native_session_id = 'stray'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, 0, "an unlinked log is never imported");
}

#[test]
fn disabled_telemetry_imports_and_reads_nothing() {
    let h = hall();
    let (_l, logs) = hall_root();
    h.run("00000000-0000-0000-0000-000000000001", A);
    claude_log(&logs, "n1", 100);
    h.observe(A, "n1", "claude-code", "checkout");
    let path = h.layout.manifest();
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest["context"] = serde_json::json!({ "telemetry": false });
    std::fs::write(&path, manifest.to_string()).unwrap();

    let r = h.report(&logs);

    assert_eq!(r.telemetry, "disabled");
    assert_eq!(r.coverage.state, "disabled");
    assert_eq!(r.total.input, Count(None));
    let stored: i64 = MemoryDb::open(h.layout.memory_db().as_std_path())
        .unwrap()
        .conn()
        .query_row("SELECT COUNT(*) FROM context_session_totals", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(stored, 0);
    let _ = &h.root;
}

#[test]
fn the_json_report_carries_the_documented_fields_and_no_content() {
    let h = hall();
    let (_l, logs) = hall_root();
    h.run("00000000-0000-0000-0000-000000000001", A);
    claude_log(&logs, "n1", 7);
    h.observe(A, "n1", "claude-code", "checkout");

    let value = serde_json::to_value(h.report(&logs)).unwrap();

    for key in [
        "feature",
        "coverage",
        "sessions",
        "total",
        "time",
        "time_gaps",
        "unattributed",
    ] {
        assert!(value.get(key).is_some(), "{key}");
    }
    assert!(!value.to_string().contains("SECRET"));
}
