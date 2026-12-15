#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use crate::action::context::usage::{ImportBatch, Imported, Roots};
use crate::store::memory::{db::MemoryDb, telemetry};
use crate::test_support::{hall_root, seeded_hall};
use camino::Utf8Path;
use rusqlite::Connection;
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

#[test]
fn a_session_with_no_ivar_session_is_attributed_to_its_native_snapshot() {
    use super::{native_key, on_native_session_start};
    use crate::domain::context::usage::Harness;
    let (_g, root) = seeded_hall();
    let (_l, logs) = hall_root();
    write(&root.join("HALL.md"), "Hall rules for everyone.\n");
    let layout = crate::store::layout::Layout::at(root.clone());
    assert_eq!(
        native_key(Harness::ClaudeCode, "native-t3"),
        "native:claude-code:native-t3"
    );
    on_native_session_start(&layout, Harness::ClaudeCode, "native-t3").unwrap();
    claude_log(&logs, "native-t3", 5000);
    claude_log(&logs, "native-other", 5000);
    let mut db = MemoryDb::open(root.join(".ivar/memory.db").as_std_path()).unwrap();
    import(db.conn_mut(), &roots(&logs), "", "native-t3").unwrap();
    import(db.conn_mut(), &roots(&logs), "", "native-other").unwrap();
    let loaded = |native| telemetry::loaded(db.conn(), "claude-code", native).unwrap();
    assert!(loaded("native-t3").is_some());
    assert!(loaded("native-other").is_none());
    drop(db);
    let input = crate::action::context::report::ReportInput {
        session: Some("native-t3".to_owned()),
        list: false,
    };
    let report = crate::action::context::report::run_with(
        &crate::action::Ctx::new(root),
        &input,
        &roots(&logs),
    )
    .unwrap()
    .value;
    let json = serde_json::to_value(report).unwrap();
    assert_eq!(json["sessions"][0]["attributed_basis"], "start_snapshot");
    assert!(!json["sessions"][0]["per_request"][0]["attributed"].is_null());
}
