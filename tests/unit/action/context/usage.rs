//! Unit tests for the usage import and its report.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use camino::{Utf8Path, Utf8PathBuf};

use super::*;
use crate::action::Ctx;
use crate::action::context::forget::{self, ForgetInput};
use crate::action::context::report::{self, ContextReport, ReportInput};
use crate::domain::name::SessionId;
use crate::domain::provider::Provider;
use crate::domain::session::{SessionState, rfc3339_now};
use crate::store::layout::Layout;
use crate::store::memory::db::MemoryDb;
use crate::test_support::{hall_root, seeded_hall};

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
        r#"{{"type":"assistant","requestId":"r-{id}","message":{{"model":"claude-sonnet-5-5","content":[{{"type":"text","text":"SECRET-OUTPUT"}}],"usage":{{"input_tokens":{input},"output_tokens":3}}}}}}"#
    );
    let prompt = r#"{"type":"user","message":{"content":"SECRET-PROMPT"}}"#;
    write(
        &base.join(format!("claude/project/{id}.jsonl")),
        &format!("{prompt}\n{line}\n"),
    );
}

fn import(
    conn: &mut Connection,
    roots: &Roots,
    session_id: &str,
    native_session_id: &str,
) -> rusqlite::Result<Imported> {
    ImportBatch::new(roots).import(conn, session_id, native_session_id)
}

fn report(root: &Utf8Path, base: &Utf8Path, id: &str) -> ContextReport {
    let input = ReportInput {
        session: Some(id.to_owned()),
        list: false,
    };
    report::run_with(&Ctx::new(root.to_owned()), &input, &roots(base))
        .unwrap()
        .value
}

/// A Codex rollout under `codex/<day>/`, `day` as `YYYY/MM/DD`, with one request.
fn codex_rollout(base: &Utf8Path, day: &str, id: &str, source: &str, input: u64) {
    let meta = format!(
        r#"{{"type":"session_meta","payload":{{"id":"{id}","source":{source},"cli_version":"0.177.3","originator":"T3 Code"}}}}"#
    );
    let usage = format!(
        r#"{{"type":"token_usage_record","payload":{{"response_id":"r-{id}","model":"gpt-x","usage":{{"input_tokens":{input},"cached_input_tokens":0,"output_tokens":1}}}}}}"#
    );
    let stamp = day.replace('/', "-");
    write(
        &base.join(format!("codex/{day}/rollout-{stamp}T10-00-00-{id}.jsonl")),
        &format!("{meta}\n{usage}\n"),
    );
}

fn spawned_by(parent: &str) -> String {
    format!(r#"{{"subagent":{{"thread_spawn":{{"parent_thread_id":"{parent}","depth":1}}}}}}"#)
}

#[test]
fn a_codex_session_counts_its_subagents_at_any_depth() {
    let (_g, root) = seeded_hall();
    let (_l, logs) = hall_root();
    codex_rollout(&logs, "2026/12/12", "parent", r#""vscode""#, 100);
    codex_rollout(&logs, "2026/12/12", "child", &spawned_by("parent"), 20);
    codex_rollout(&logs, "2026/12/13", "grandchild", &spawned_by("child"), 3);
    codex_rollout(&logs, "2026/12/12", "stranger", r#""exec""#, 7);

    let s = report(&root, &logs, "parent").sessions.remove(0);

    assert_eq!((s.requests, s.observed_input), (3, 123));
    let db = MemoryDb::open(root.join(".ivar/memory.db").as_std_path()).unwrap();
    let agents: Vec<String> = db
        .conn()
        .prepare(
            "SELECT agent_id FROM context_requests
              WHERE native_session_id = 'parent' ORDER BY agent_id",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(agents, ["", "child", "grandchild"]);
}

#[test]
fn a_subagent_rollout_is_never_a_session_of_its_own() {
    let (_g, root) = seeded_hall();
    let (_l, logs) = hall_root();
    let mut db = MemoryDb::open(root.join(".ivar/memory.db").as_std_path()).unwrap();
    codex_rollout(&logs, "2026/12/12", "parent", r#""vscode""#, 100);
    // Stored as a session before it was known to be a subagent.
    codex_rollout(&logs, "2026/12/12", "child", r#""vscode""#, 20);
    assert_eq!(
        import(db.conn_mut(), &roots(&logs), "", "child").unwrap(),
        Imported::Yes
    );
    codex_rollout(&logs, "2026/12/12", "child", &spawned_by("parent"), 20);

    assert_eq!(
        import(db.conn_mut(), &roots(&logs), "", "child").unwrap(),
        Imported::Subagent
    );
    let stored: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM context_session_totals WHERE native_session_id = 'child'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, 0);
    assert_eq!(
        import(db.conn_mut(), &roots(&logs), "", "parent").unwrap(),
        Imported::Yes
    );
    let input: i64 = db
        .conn()
        .query_row(
            "SELECT input FROM context_session_totals WHERE native_session_id = 'parent'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(input, 120);
}

#[test]
fn parent_import_reconciles_standalone_descendants_even_when_unchanged() {
    let (_g, root) = seeded_hall();
    let (_l, logs) = hall_root();
    let mut db = MemoryDb::open(root.join(".ivar/memory.db").as_std_path()).unwrap();
    let roots = roots(&logs);
    let day = "2026/12/12";
    let later = "2026/12/13";
    codex_rollout(&logs, day, "parent", r#""exec""#, 100);
    codex_rollout(&logs, later, "other", r#""exec""#, 7);
    for (id, date) in [("child", day), ("grandchild", later)] {
        codex_rollout(&logs, date, id, r#""exec""#, 10);
        assert_eq!(
            import(db.conn_mut(), &roots, "", id).unwrap(),
            Imported::Yes
        );
    }
    let stale_totals = telemetry::totals(db.conn(), Some("grandchild"))
        .unwrap()
        .remove(0);
    let stale_requests = telemetry::requests(db.conn(), "codex", "grandchild").unwrap();

    codex_rollout(&logs, day, "child", &spawned_by("parent"), 20);
    codex_rollout(&logs, later, "grandchild", &spawned_by("child"), 3);
    let mut batch = ImportBatch::new(&roots);
    assert_eq!(
        batch.import(db.conn_mut(), "", "other").unwrap(),
        Imported::Yes
    );
    assert_eq!(
        batch.import(db.conn_mut(), "", "parent").unwrap(),
        Imported::Yes
    );
    for id in ["child", "grandchild"] {
        assert!(telemetry::totals(db.conn(), Some(id)).unwrap().is_empty());
        assert!(
            telemetry::requests(db.conn(), "codex", id)
                .unwrap()
                .is_empty()
        );
    }

    let stale_load = Load {
        source_id: "source".to_owned(),
        observability: "inferred".to_owned(),
        tokens: crate::domain::context::TokenRange { min: 1, max: 1 },
    };
    telemetry::replace(db.conn_mut(), &stale_totals, &stale_requests, &[stale_load]).unwrap();
    assert_eq!(
        batch.import(db.conn_mut(), "", "parent").unwrap(),
        Imported::Unchanged
    );
    assert!(
        telemetry::totals(db.conn(), Some("grandchild"))
            .unwrap()
            .is_empty()
    );
    assert!(
        telemetry::requests(db.conn(), "codex", "grandchild")
            .unwrap()
            .is_empty()
    );
    assert!(
        telemetry::loaded(db.conn(), "codex", "grandchild")
            .unwrap()
            .is_none()
    );
    let parent = telemetry::totals(db.conn(), Some("parent"))
        .unwrap()
        .remove(0);
    assert_eq!((parent.requests, parent.input), (3, 123));
}

#[test]
fn failed_telemetry_deletion_keeps_requests_and_totals() {
    let (_g, root) = seeded_hall();
    let (_l, logs) = hall_root();
    let mut db = MemoryDb::open(root.join(".ivar/memory.db").as_std_path()).unwrap();
    claude_log(&logs, "native", 10);
    import(db.conn_mut(), &roots(&logs), "", "native").unwrap();
    db.conn()
        .execute_batch(
            "CREATE TEMP TRIGGER reject_total_delete BEFORE DELETE ON context_session_totals
             BEGIN SELECT RAISE(ABORT, 'reject delete'); END;",
        )
        .unwrap();

    assert!(telemetry::delete_session(db.conn(), "claude-code", "native").is_err());
    assert_eq!(
        telemetry::totals(db.conn(), Some("native")).unwrap().len(),
        1
    );
    assert_eq!(
        telemetry::requests(db.conn(), "claude-code", "native")
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_session_with_no_inventory_attributes_nothing_and_stores_no_payload() {
    let (_g, root) = seeded_hall();
    let (_l, logs) = hall_root();
    claude_log(&logs, "native-1", 1000);

    let found = report(&root, &logs, "native-1");

    let s = &found.sessions[0];
    assert_eq!((s.requests, s.observed_input, s.output), (1, 1000, 3));
    assert!(s.attributed.is_none());
    assert_eq!(s.per_request[0].unattributed.min, 1000);
    assert_eq!(s.cost_source, "pricing");
    assert_eq!(s.latency, "deferred");
    // The log reported no cache fields: unknown, not zero.
    let json = serde_json::to_value(&found).unwrap();
    assert_eq!(json["sessions"][0]["cached"], "unknown");
    let mut stored = Vec::new();
    for file in ["memory.db", "memory.db-wal"] {
        stored.extend(std::fs::read(root.join(".ivar").join(file)).unwrap_or_default());
    }
    let stored = String::from_utf8_lossy(&stored);
    assert!(!stored.contains("SECRET-OUTPUT") && !stored.contains("SECRET-PROMPT"));
}

#[test]
fn each_session_is_attributed_only_to_its_own_inventory() {
    let (_g, root) = seeded_hall();
    let (_l, logs) = hall_root();
    write(&root.join("HALL.md"), "Hall rules for everyone.\n");
    assert!(
        crate::action::context::snapshot::on_session_start(
            &root,
            "ivar-a",
            crate::domain::provider::Provider::ClaudeCode,
            "x"
        )
        .is_none()
    );
    claude_log(&logs, "native-a", 5000);
    claude_log(&logs, "native-b", 5000);
    let mut db = MemoryDb::open(root.join(".ivar/memory.db").as_std_path()).unwrap();
    // Both run at the same time; only one is an `ivar` session.
    import(db.conn_mut(), &roots(&logs), "ivar-a", "native-a").unwrap();
    import(db.conn_mut(), &roots(&logs), "", "native-b").unwrap();

    let loaded = |native| telemetry::loaded(db.conn(), "claude-code", native).unwrap();

    assert!(loaded("native-a").is_some());
    assert!(loaded("native-b").is_none());
}

#[test]
fn a_codex_rollout_hosted_by_t3_imports_with_its_host() {
    let (_g, root) = seeded_hall();
    let (_l, logs) = hall_root();
    let rollout = logs.join("codex/2026/12/07/rollout-2026-12-07T10-00-00-abc.jsonl");
    write(
        &rollout,
        concat!(
            r#"{"type":"session_meta","payload":{"cli_version":"0.174.0","originator":"T3 Code"}}"#,
            "\n",
            r#"{"type":"token_usage_record","payload":{"response_id":"a","model":"gpt-x","usage":{"input_tokens":70,"cached_input_tokens":0,"output_tokens":1}}}"#,
            "\n",
        ),
    );

    let s = report(&root, &logs, "abc").sessions.remove(0);
    std::fs::remove_file(rollout).unwrap();

    // The explicit target still resolves when invoked from an unsupported session.
    for provider in [Provider::OpenCode, Provider::Omp] {
        let id = SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap();
        let view = Layout::at(root.clone()).discovery_session(&id);
        std::fs::create_dir_all(&view).unwrap();
        SessionState::new(provider, rfc3339_now())
            .write(&view)
            .unwrap();

        let target = report(&view, &logs, "abc").sessions.remove(0);
        assert_eq!(target.harness, "codex");
        assert_eq!(target.observed_input, 70);

        let refused = report::run_with(
            &Ctx::new(root.clone()),
            &ReportInput {
                session: Some(id.to_string()),
                list: false,
            },
            &roots(&logs),
        )
        .unwrap_err();
        assert_eq!(refused.code, "context.unsupported");
        assert!(refused.what.contains(provider.id()));
    }

    assert_eq!(s.harness, "codex");
    assert_eq!(s.host.as_deref(), Some("T3 Code"));
    let capabilities = serde_json::to_value(&s.capabilities).unwrap();
    assert_eq!(capabilities["provider"], "t3");
    assert_eq!(capabilities["harness"], "codex");
    assert_eq!(
        capabilities["features"]["verified_telemetry_version"],
        "0.174.0"
    );
    assert_eq!(
        capabilities["features"]["telemetry_import"]["state"],
        "verified"
    );
    assert_eq!(
        capabilities["features"]["gateway_importer"]["state"],
        "partial"
    );
    assert_eq!(s.observed_input, 70);
    assert_eq!((s.cost_usd, s.cost_source.as_str()), (None, "unknown"));
}

#[test]
fn a_missing_log_is_said_and_a_broken_one_counts_its_losses() {
    let (_g, root) = seeded_hall();
    let (_l, logs) = hall_root();
    let ctx = Ctx::new(root.clone());
    let missing = report::run_with(
        &ctx,
        &ReportInput {
            session: Some("nothing".to_owned()),
            list: false,
        },
        &roots(&logs),
    )
    .unwrap_err();
    assert_eq!(missing.code, "context.no_telemetry");
    assert!(missing.what.contains("no harness log"));

    write(&logs.join("claude/p/broken.jsonl"), "{not json\n\u{0}\n");
    assert_eq!(report(&root, &logs, "broken").sessions[0].lost_lines, 2);
    assert_eq!(
        import(
            MemoryDb::open(root.join(".ivar/memory.db").as_std_path())
                .unwrap()
                .conn_mut(),
            &roots(&logs),
            "",
            "../escape",
        )
        .unwrap(),
        Imported::Missing
    );
}

#[test]
fn an_unchanged_log_is_not_imported_again_and_forget_telemetry_deletes_it() {
    let (_g, root) = seeded_hall();
    let (_l, logs) = hall_root();
    claude_log(&logs, "native-1", 10);
    let path: Utf8PathBuf = root.join(".ivar/memory.db");
    let mut db = MemoryDb::open(path.as_std_path()).unwrap();
    let run = |db: &mut MemoryDb| import(db.conn_mut(), &roots(&logs), "", "native-1").unwrap();
    assert_eq!(run(&mut db), Imported::Yes);
    assert_eq!(run(&mut db), Imported::Unchanged);
    drop(db);

    let input = ForgetInput {
        snapshot: None,
        telemetry: true,
        captures: false,
    };
    let done = forget::run(&Ctx::new(root.clone()), &input).unwrap().value;

    assert_eq!((done.telemetry, done.snapshots), (1, 0));
    let db = MemoryDb::open(path.as_std_path()).unwrap();
    assert!(telemetry::totals(db.conn(), None).unwrap().is_empty());
    assert!(
        telemetry::requests(db.conn(), "claude-code", "native-1")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_hall_that_disabled_telemetry_imports_nothing() {
    let (_g, root) = seeded_hall();
    let (_l, logs) = hall_root();
    claude_log(&logs, "native-1", 10);
    let manifest = root.join("ivar.json");
    let mut json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest).unwrap()).unwrap();
    json["context"] = serde_json::json!({"telemetry": false});
    write(&manifest, &json.to_string());

    let input = ReportInput {
        session: Some("native-1".to_owned()),
        list: false,
    };
    let refused = report::run_with(&Ctx::new(root), &input, &roots(&logs)).unwrap_err();

    assert!(refused.what.contains("context.telemetry"));
}

#[test]
fn a_log_rewritten_to_the_same_size_is_imported_again() {
    let (_g, root) = seeded_hall();
    let (_l, logs) = hall_root();
    claude_log(&logs, "native-1", 10);
    let path: Utf8PathBuf = root.join(".ivar/memory.db");
    let mut db = MemoryDb::open(path.as_std_path()).unwrap();
    let run = |db: &mut MemoryDb| import(db.conn_mut(), &roots(&logs), "", "native-1").unwrap();
    assert_eq!(run(&mut db), Imported::Yes);

    // Same byte length, different usage, and a later modification time.
    claude_log(&logs, "native-1", 20);
    let log = logs.join("claude/project/native-1.jsonl");
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(&log)
        .unwrap()
        .set_modified(later)
        .unwrap();

    assert_eq!(run(&mut db), Imported::Yes);
}

#[test]
fn sessions_with_no_requests_leave_totals_known_and_add_reported_costs() {
    let (_g, root) = seeded_hall();
    let (_l, logs) = hall_root();
    let request = r#"{"type":"assistant","requestId":"r-1","message":{"model":"claude-sonnet-5-5","usage":{"input_tokens":10,"cache_read_input_tokens":90,"cache_creation_input_tokens":0,"output_tokens":3}}}"#;
    write(
        &logs.join("claude/project/known.jsonl"),
        &format!("{request}\n"),
    );
    write(
        &logs.join("claude/project/empty.jsonl"),
        "{\"type\":\"user\",\"message\":{\"content\":\"hi\"}}\n",
    );
    write(
        &logs.join("claude/project/charged.jsonl"),
        "{\"type\":\"cost-state\",\"totalCostUSD\":1.5,\"hasUnknownModelCost\":false}\n",
    );
    let mut db = MemoryDb::open(root.join(".ivar/memory.db").as_std_path()).unwrap();
    for id in ["known", "empty", "charged"] {
        import(db.conn_mut(), &roots(&logs), "", id).unwrap();
    }
    drop(db);

    let input = ReportInput {
        session: None,
        list: true,
    };
    let found = report::run_with(&Ctx::new(root.clone()), &input, &roots(&logs))
        .unwrap()
        .value;

    let json = serde_json::to_value(&found).unwrap();
    let list = &json["list"];
    assert_eq!(list["sessions"].as_array().unwrap().len(), 3);
    let known = list["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["native_session"] == "known")
        .unwrap();
    assert_eq!(list["total"]["requests"], 1);
    assert_eq!(list["total"]["cached"], known["cached"]);
    assert!(list["total"]["cached"].is_u64(), "{list}");
    assert_eq!(
        list["total"]["cost_usd"],
        known["cost_usd"].as_f64().unwrap() + 1.5
    );
}

#[test]
fn list_reports_every_imported_session_newest_first_with_a_total() {
    use crate::error::WriteHuman;
    let (_g, root) = seeded_hall();
    let (_l, logs) = hall_root();
    let mut db = MemoryDb::open(root.join(".ivar/memory.db").as_std_path()).unwrap();
    for (id, input) in [("native-old", 1000), ("native-new", 500), ("native-gw", 7)] {
        claude_log(&logs, id, input);
        import(db.conn_mut(), &roots(&logs), "", id).unwrap();
    }
    db.conn()
        .execute_batch(
            "UPDATE context_session_totals SET imported_at = '2026-01-01T00:00:00Z'
               WHERE native_session_id = 'native-old';
             UPDATE context_session_totals SET imported_at = '2026-01-02T00:00:00Z'
               WHERE native_session_id = 'native-new';
             UPDATE context_session_totals SET harness = 'omnirouter'
               WHERE native_session_id = 'native-gw';",
        )
        .unwrap();
    drop(db);

    let input = ReportInput {
        session: None,
        list: true,
    };
    let found = report::run_with(&Ctx::new(root.clone()), &input, &roots(&logs))
        .unwrap()
        .value;

    let json = serde_json::to_value(&found).unwrap();
    let list = &json["list"];
    assert_eq!(list["sessions"].as_array().unwrap().len(), 2);
    assert_eq!(list["sessions"][0]["native_session"], "native-new");
    assert_eq!(list["sessions"][1]["harness"], "claude-code");
    assert_eq!(list["sessions"][1]["session"], "");
    assert_eq!(list["sessions"][1]["imported_at"], "2026-01-01T00:00:00Z");
    assert_eq!(list["total"]["requests"], 2);
    assert_eq!(list["total"]["observed_input"], 1500);
    assert_eq!(list["total"]["output"], 6);
    // No log reported cache reads: the total is unknown, not zero.
    assert_eq!(list["total"]["cached"], "unknown");
    assert!(list["total"]["cost_usd"].as_f64().unwrap() > 0.0);
    assert_eq!(json["sessions"], serde_json::json!([]));
    let mut text = Vec::new();
    found.write_human(&mut text).unwrap();
    let text = String::from_utf8(text).unwrap();
    assert!(text.contains("total of 2 sessions"), "{text}");
}

#[test]
fn attributed_is_labelled_as_an_estimate_from_the_start_snapshot() {
    use crate::error::WriteHuman;
    let (_g, root) = seeded_hall();
    let (_l, logs) = hall_root();
    write(&root.join("HALL.md"), "Hall rules for everyone.\n");
    assert!(
        crate::action::context::snapshot::on_session_start(
            &root,
            "ivar-a",
            Provider::ClaudeCode,
            "x"
        )
        .is_none()
    );
    claude_log(&logs, "native-a", 5000);
    claude_log(&logs, "native-b", 5000);
    let mut db = MemoryDb::open(root.join(".ivar/memory.db").as_std_path()).unwrap();
    import(db.conn_mut(), &roots(&logs), "ivar-a", "native-a").unwrap();
    import(db.conn_mut(), &roots(&logs), "", "native-b").unwrap();
    drop(db);
    let rendered = |id: &str| {
        let found = report(&root, &logs, id);
        let mut text = Vec::new();
        found.write_human(&mut text).unwrap();
        (
            serde_json::to_value(&found).unwrap(),
            String::from_utf8(text).unwrap(),
        )
    };

    let (json, text) = rendered("native-a");
    assert_eq!(json["sessions"][0]["attributed_basis"], "start_snapshot");
    assert!(
        text.contains("attributed (estimated from the session's start snapshot)"),
        "{text}"
    );

    let (json, text) = rendered("native-b");
    assert!(json["sessions"][0]["attributed_basis"].is_null());
    assert!(text.contains("did not start through `ivar`"), "{text}");
}
