#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::{Value, json};

use super::*;
use crate::store::memory::db::MemoryDb;

const NOW: &str = "2026-12-31T12:00:00.000000000Z";
const AT: &str = "2026-12-31T11:30:00.123000000Z";
const CUT: &str = "2026-12-01T12:00:00.000000000Z";

fn database() -> (tempfile::TempDir, MemoryDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDb::open(&dir.path().join("memory.db")).unwrap();
    (dir, db)
}

fn observation(
    db: &MemoryDb,
    id: &str,
    at: &str,
    (provider, native, binding): (&str, &str, &str),
    (source, origin, importance): (&str, &str, u8),
) {
    db.conn()
        .execute(
            "INSERT OR IGNORE INTO observations
            (event_id, occurred_at, provider, native_session_id, session_id, source_event,
             origin, importance, ivar_version, feature, parent_feature, repo, attempt_id, body)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'test', 'checkout', '', 'web', '', 'stored body')",
            rusqlite::params![
                id, at, provider, native, binding, source, origin, importance
            ],
        )
        .unwrap();
}

const PROMPT: (&str, &str, u8) = ("session.prompted", "user", 1);

fn read(dir: &tempfile::TempDir, session: Option<&str>) -> Value {
    serde_json::to_value(read_at(&dir.path().join("memory.db"), session, NOW).unwrap()).unwrap()
}

#[test]
fn ordered_bounded_identity_is_independent_of_insertion_and_replays() {
    let mut reports = Vec::new();
    for reverse in [false, true] {
        let (dir, db) = database();
        let mut events: Vec<_> = (0..13)
            .flat_map(|group| {
                (0..9)
                    .map(move |event| (format!("{group:02}-{event}"), format!("native-{group:02}")))
            })
            .collect();
        if reverse {
            events.reverse();
        }
        for (id, native) in &events {
            observation(&db, id, AT, ("codex", native, ""), PROMPT);
        }
        observation(&db, "12-8", AT, ("codex", "native-12", "ignored"), PROMPT);
        let report = read(&dir, None);
        assert_eq!(report["status"], "ok");
        let sessions = report["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), 12);
        let identity: Vec<_> = (1..13)
            .rev()
            .map(|group| {
                let native = format!("native-{group:02}");
                let ids: Vec<_> = (1..9)
                    .rev()
                    .map(|event| format!("{group:02}-{event}"))
                    .collect();
                ("codex", native, ids)
            })
            .collect();
        assert_eq!(
            report["snapshot_id"],
            hash::bytes(&serde_json::to_vec(&identity).unwrap())
        );
        for (session, (provider, native, ids)) in sessions.iter().zip(&identity) {
            assert_eq!(session["provider"], *provider);
            assert_eq!(session["native_session_id"], *native);
            assert_eq!(session["session_id"], "");
            assert_eq!(session["truncated"], true);
            let events = session["events"].as_array().unwrap();
            assert_eq!(events.len(), 8);
            for (event, id) in events.iter().zip(ids) {
                assert_eq!(
                    *event,
                    json!({
                        "event_id": id, "occurred_at": AT, "source_event": "session.prompted",
                        "feature": "checkout", "repo": "web", "body": "stored body"
                    })
                );
            }
        }
        reports.push(report);
    }
    assert_eq!(reports[0], reports[1]);
}

#[test]
fn selects_only_retained_signals_as_of_snapshot_and_respects_closure() {
    let (dir, db) = database();
    let closed = ("codex", "closed", "closed-binding");
    let open = ("codex", "open", "open-binding");
    observation(&db, "exact-cutoff", CUT, closed, PROMPT);
    observation(
        &db,
        "older",
        "2026-12-01T11:59:59.999999999Z",
        closed,
        PROMPT,
    );
    observation(&db, "tool-six", AT, closed, ("session.tool", "agent", 6));
    observation(&db, "tool-five", AT, closed, ("session.tool", "agent", 5));
    observation(
        &db,
        "agent-prompt",
        AT,
        closed,
        ("session.prompted", "agent", 9),
    );
    observation(&db, "ended", NOW, closed, ("session.ended", "agent", 9));
    observation(
        &db,
        "future",
        "2026-12-31T12:00:00.000000001Z",
        closed,
        PROMPT,
    );
    observation(&db, "open-prompt", AT, open, PROMPT);
    observation(
        &db,
        "open-tool",
        "2026-12-31T11:30:01.000000000Z",
        open,
        ("session.tool", "agent", 5),
    );
    observation(
        &db,
        "future-end",
        "2026-12-31T12:00:01.000000000Z",
        open,
        ("session.ended", "agent", 1),
    );

    let report = read(&dir, None);
    assert_eq!(report["sessions"].as_array().unwrap().len(), 1);
    let closed = &report["sessions"][0];
    assert_eq!(closed["session_id"], "closed-binding");
    assert_eq!(closed["truncated"], false);
    let events = closed["events"].as_array().unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["event_id"], "tool-six");
    assert_eq!(events[1]["event_id"], "exact-cutoff");
    assert_eq!(
        read(&dir, Some("open-binding"))["sessions"][0]["events"][0]["event_id"],
        "open-prompt"
    );

    let missing = read(&dir, Some("does-not-exist"));
    assert_eq!(missing["status"], "empty");
    assert!(missing["snapshot_id"].is_null());
    assert_eq!(missing["sessions"], json!([]));
}

#[test]
fn exact_alias_resolves_the_conversation_and_rejects_cross_provider_collisions() {
    let (dir, db) = database();
    observation(&db, "a", AT, ("codex", "native", "binding"), PROMPT);
    observation(&db, "b", AT, ("codex", "native", ""), PROMPT);
    observation(&db, "c", AT, ("claude-code", "native", "other"), PROMPT);
    observation(&db, "d", AT, ("codex", "other-native", "native"), PROMPT);

    for selector in ["native", "Native"] {
        let outcome = read_at(&dir.path().join("memory.db"), Some(selector), NOW);
        if selector == "native" {
            assert_eq!(outcome.unwrap_err().code, AMBIGUOUS);
        } else {
            assert_eq!(outcome.unwrap().value.status, "empty");
        }
    }
    let report = read(&dir, Some("binding"));
    let conversation = &report["sessions"][0];
    assert_eq!(conversation["session_id"], "");
    assert_eq!(conversation["events"].as_array().unwrap().len(), 2);
    assert_eq!(conversation["events"][0]["event_id"], "b");
}

#[test]
fn empty_selector_matches_no_unbound_conversations() {
    let (dir, db) = database();
    for native in ["first", "second"] {
        observation(&db, native, AT, ("codex", native, ""), PROMPT);
        let report = read(&dir, Some(""));
        assert_eq!(report["status"], "empty");
        assert_eq!(report["sessions"], json!([]));
    }
}

#[test]
fn unreadable_and_incompatible_databases_have_distinct_reasons() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("memory.db");
    std::fs::write(&path, b"this is not a SQLite database").unwrap();
    assert_eq!(read(&dir, None)["reason"], UNREADABLE);
    std::fs::remove_file(&path).unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE foreign_data (x); PRAGMA application_id = 7;")
        .unwrap();
    drop(conn);
    assert_eq!(read(&dir, None)["reason"], INCOMPATIBLE);
}

#[test]
fn evidence_respects_an_exclusive_database_lock() {
    let (dir, db) = database();
    observation(&db, "event", AT, ("codex", "native", ""), PROMPT);
    drop(db);
    let writer = rusqlite::Connection::open(dir.path().join("memory.db")).unwrap();
    writer
        .execute_batch("PRAGMA journal_mode = DELETE; BEGIN EXCLUSIVE;")
        .unwrap();

    assert_eq!(read(&dir, Some("native"))["reason"], UNREADABLE);

    writer.execute_batch("ROLLBACK;").unwrap();
    assert_eq!(read(&dir, Some("native"))["status"], "ok");
}

#[test]
fn orphaned_wal_is_unavailable_without_creating_a_shared_memory_file() {
    let (dir, db) = database();
    drop(db);
    let writer = MemoryDb::open(&dir.path().join("memory.db")).unwrap();
    writer
        .conn()
        .execute_batch("PRAGMA wal_autocheckpoint = 0;")
        .unwrap();
    observation(&writer, "wal-event", AT, ("codex", "native", ""), PROMPT);

    let copy = tempfile::tempdir().unwrap();
    for name in ["memory.db", "memory.db-wal"] {
        std::fs::copy(dir.path().join(name), copy.path().join(name)).unwrap();
    }
    let report = read(&copy, None);
    assert_eq!(report["reason"], UNREADABLE);
    assert!(!copy.path().join("memory.db-shm").exists());
}
