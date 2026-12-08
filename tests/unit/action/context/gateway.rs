//! Unit tests for the opt-in OmniRouter source.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use camino::Utf8Path;
use rusqlite::Connection;

use super::*;
use crate::action::Ctx;
use crate::action::context::report::{self, ReportInput};
use crate::action::context::usage::Roots;
use crate::store::memory::db::MemoryDb;
use crate::test_support::{hall_root, seeded_hall};

/// The v16.4.2 tables, restricted to what the importer reads plus the columns
/// it must never read.
const SCHEMA: &str = "
CREATE TABLE _omniroute_migrations (id INTEGER PRIMARY KEY, name TEXT);
INSERT INTO _omniroute_migrations (id, name) VALUES (1, 'init'), (2, 'sessions');
CREATE TABLE agent_sessions (
    id TEXT PRIMARY KEY, client TEXT, client_session_id TEXT, account_label TEXT,
    first_seen_at TEXT, last_seen_at TEXT);
CREATE TABLE usage_history (
    id INTEGER PRIMARY KEY, provider TEXT, model TEXT, tokens_input INTEGER,
    tokens_output INTEGER, tokens_cache_read INTEGER, tokens_cache_creation INTEGER,
    tokens_reasoning INTEGER, timestamp TEXT, endpoint TEXT, agent_session_id TEXT,
    account_key TEXT, api_key_id TEXT);
INSERT INTO agent_sessions VALUES
    ('s1', 'claude-code', '', 'SECRET-LABEL', '2026-12-07T10:00:00Z', '2026-12-07T11:00:00Z');
INSERT INTO usage_history VALUES
    (1, 'anthropic', 'claude-sonnet-5-5', 100, 10, 40, 5, 0, '2026-12-07T10:00:00Z', '/v1/messages', 's1', 'SECRET-KEY', 'SECRET-API'),
    (2, 'anthropic', 'claude-sonnet-5-5', 200, 20, 0, 0, 0, '2026-12-07T10:30:00Z', '/v1/messages', 's1', 'SECRET-KEY', 'SECRET-API'),
    (3, 'openai', 'gpt-x', 7, 3, NULL, NULL, 2, '2026-12-07T10:45:00Z', '/v1/responses', 's1', 'SECRET-KEY', 'SECRET-API'),
    (4, 'openai', 'gpt-x', 1, 1, 0, 0, 0, '2026-12-07T10:50:00Z', '/v1/responses', NULL, 'SECRET-KEY', 'SECRET-API');
";

fn fixture(dir: &Utf8Path, schema: &str) -> camino::Utf8PathBuf {
    let path = dir.join("storage.sqlite");
    Connection::open(&path)
        .unwrap()
        .execute_batch(schema)
        .unwrap();
    path
}

fn memory(dir: &Utf8Path) -> MemoryDb {
    MemoryDb::open(dir.join("memory.db").as_std_path()).unwrap()
}

#[test]
fn a_v16_4_2_database_imports_totals_per_session_and_model() {
    let (_g, dir) = hall_root();
    let path = fixture(&dir, SCHEMA);
    let mut db = memory(&dir);

    let status = import(db.conn_mut(), Some(&path)).unwrap();

    assert_eq!(status, Status::Imported { sessions: 2 });
    let report = report(db.conn(), &status).unwrap();
    assert_eq!(report.method, "gateway");
    assert_eq!(report.tokenizer, "provider");
    assert_eq!(report.attribution, "unattributed");
    let s1 = report.sessions.iter().find(|s| s.id == "s1").unwrap();
    assert_eq!(
        (s1.requests, s1.client.as_deref()),
        (3, Some("claude-code"))
    );
    let sonnet = s1
        .models
        .iter()
        .find(|m| m.route == "anthropic/claude-sonnet-5-5")
        .unwrap();
    assert_eq!(sonnet.model.as_deref(), Some("claude-sonnet-5-5"));
    assert_eq!(
        (
            sonnet.input,
            sonnet.output,
            sonnet.cache_read,
            sonnet.cache_written
        ),
        (300, 30, Some(40), Some(5))
    );
    let unassigned = report
        .sessions
        .iter()
        .find(|s| s.id == "unassigned")
        .unwrap();
    assert_eq!(unassigned.requests, 1);
}

#[test]
fn no_imported_row_carries_an_ivar_session_id_or_a_secret() {
    let (_g, dir) = hall_root();
    let path = fixture(&dir, SCHEMA);
    let mut db = memory(&dir);
    import(db.conn_mut(), Some(&path)).unwrap();

    let linked: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM context_session_totals WHERE session_id <> ''",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let loads: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM context_loads", [], |r| r.get(0))
        .unwrap();
    drop(db);

    assert_eq!((linked, loads), (0, 0));
    let stored =
        String::from_utf8_lossy(&std::fs::read(dir.join("memory.db")).unwrap()).into_owned();
    assert!(!stored.contains("SECRET"));
}

#[test]
fn a_missing_column_is_a_measurement_gap_and_imports_nothing() {
    let (_g, dir) = hall_root();
    let schema = format!("{SCHEMA} ALTER TABLE usage_history DROP COLUMN tokens_cache_read;");
    let path = fixture(&dir, &schema);
    let mut db = memory(&dir);

    let status = import(db.conn_mut(), Some(&path)).unwrap();

    assert_eq!(
        status,
        Status::Gap(vec!["usage_history.tokens_cache_read".to_owned()])
    );
    let rows: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM context_session_totals", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(rows, 0);
}

#[test]
fn a_missing_column_the_importer_never_selects_still_imports() {
    let (_g, dir) = hall_root();
    let schema = format!("{SCHEMA} ALTER TABLE usage_history DROP COLUMN tokens_reasoning;");
    let path = fixture(&dir, &schema);
    let mut db = memory(&dir);

    let status = import(db.conn_mut(), Some(&path)).unwrap();

    assert!(matches!(status, Status::Imported { .. }), "{status:?}");
}

#[test]
fn a_missing_table_or_file_is_reported_and_not_fatal() {
    let (_g, dir) = hall_root();
    let mut db = memory(&dir);
    let empty = fixture(&dir, "CREATE TABLE unrelated (x INTEGER);");

    assert!(matches!(
        import(db.conn_mut(), Some(&empty)).unwrap(),
        Status::Gap(gaps) if gaps.contains(&"usage_history".to_owned())
    ));
    assert_eq!(
        import(db.conn_mut(), Some(&dir.join("absent.sqlite"))).unwrap(),
        Status::Missing
    );
    assert_eq!(import(db.conn_mut(), None).unwrap(), Status::Missing);
    std::fs::write(dir.join("garbage.sqlite"), "not a database at all").unwrap();
    assert!(matches!(
        import(db.conn_mut(), Some(&dir.join("garbage.sqlite"))).unwrap(),
        Status::Gap(_)
    ));
}

#[test]
fn the_gateway_database_is_never_written() {
    let (_g, dir) = hall_root();
    let path = fixture(&dir, SCHEMA);
    let before = std::fs::read(&path).unwrap();
    let mut db = memory(&dir);

    import(db.conn_mut(), Some(&path)).unwrap();

    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(!dir.join("storage.sqlite-wal").exists());
}

fn opt_in(root: &Utf8Path, gateway: Option<&Utf8Path>) {
    let file = root.join("ivar.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    manifest["context"] = match gateway {
        Some(path) => serde_json::json!({"gateway": "omnirouter", "path": path}),
        None => serde_json::json!({"gateway": "omnirouter"}),
    };
    std::fs::write(&file, manifest.to_string()).unwrap();
}

fn run(root: &Utf8Path) -> crate::action::context::report::ContextReport {
    let input = ReportInput::default();
    report::run_with(&Ctx::new(root.to_owned()), &input, &Roots::default())
        .unwrap()
        .value
}

#[test]
fn the_report_lists_the_gateway_apart_and_only_when_the_hall_opted_in() {
    let (_g, root) = seeded_hall();
    let (_l, dir) = hall_root();
    let path = fixture(&dir, SCHEMA);

    // Off: no gateway section, and nothing to report at all.
    let off = report::run_with(
        &Ctx::new(root.clone()),
        &ReportInput::default(),
        &Roots::default(),
    );
    assert!(off.is_err());

    opt_in(&root, Some(&path));
    let found = run(&root);

    assert!(found.sessions.is_empty());
    let json = serde_json::to_value(&found).unwrap();
    assert_eq!(json["gateway"]["status"], "imported");
    assert_eq!(json["gateway"]["capability"]["state"], "partial");
    assert_eq!(
        json["gateway"]["capability"]["detail"],
        "opt-in, unattributed totals"
    );
    let mut text = Vec::new();
    crate::error::WriteHuman::write_human(&found, &mut text).unwrap();
    let text = String::from_utf8(text).unwrap();
    assert!(
        text.contains("partial — opt-in, unattributed totals"),
        "{text}"
    );
    assert!(text.contains("provider's tokenizer"), "{text}");
    assert!(text.contains("claude-sonnet-5-5"), "{text}");
}

#[test]
fn an_opted_in_hall_without_a_gateway_database_still_reports() {
    let (_g, root) = seeded_hall();
    let (_l, dir) = hall_root();
    opt_in(&root, Some(&dir.join("absent.sqlite")));

    let json = serde_json::to_value(run(&root)).unwrap();

    assert_eq!(json["gateway"]["status"], "missing");
}

#[test]
fn doctor_reports_a_gap_and_a_missing_gateway_without_failing() {
    use crate::domain::finding::Severity;
    let (_g, root) = seeded_hall();
    let (_l, dir) = hall_root();
    let gateway = |root: &Utf8Path| {
        crate::action::hall::doctor(&Ctx::new(root.to_owned()))
            .unwrap()
            .value
            .findings
            .into_iter()
            .filter(|f| f.code.starts_with("context.") && f.code != "context.pricing_stale")
            .collect::<Vec<_>>()
    };
    assert!(gateway(&root).is_empty());

    opt_in(&root, Some(&dir.join("absent.sqlite")));
    let missing = gateway(&root);
    assert_eq!(missing[0].code, "context.gateway_missing");

    let gap = fixture(&dir, "CREATE TABLE usage_history (provider TEXT);");
    opt_in(&root, Some(&gap));
    let found = gateway(&root);
    assert_eq!(found[0].code, "context.measurement_gap");
    assert_eq!(found[0].severity, Severity::Warning);
}
