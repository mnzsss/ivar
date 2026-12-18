#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::Utf8PathBuf;

use super::{Verdict, classify_quick_check};
use crate::action::Ctx;
use crate::action::hall::{DoctorOutcome, Finding, InitInput, doctor, init};
use crate::domain::mcp::McpServerDef;
use crate::store::graph::db::GraphDb;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::memory::db::MemoryDb;
use crate::store::memory::schema::{APPLICATION_ID, MEMORY_SCHEMA_VERSION};

fn initialised_hall() -> (tempfile::TempDir, Utf8PathBuf, Layout) {
    let (guard, root) = crate::test_support::hall_root();
    init(
        &Ctx::new(root.clone()),
        &InitInput {
            path: Utf8PathBuf::from("."),
            name: Some("acme".to_owned()),
            provider: None,
            git: false,
            origin: None,
        },
    )
    .unwrap();
    let layout = Layout::at(root.clone());
    (guard, root, layout)
}

fn legacy_graph_at(layout: &Layout) {
    let db = GraphDb::open(layout.memory_db().as_std_path()).unwrap();
    db.insert_repo("legacy", "/x/legacy", "main", None).unwrap();
}

fn finding<'a>(report: &'a DoctorOutcome, code: &str) -> &'a Finding {
    report
        .findings
        .iter()
        .find(|finding| finding.code == code)
        .unwrap_or_else(|| panic!("no `{code}` finding in {:?}", report.findings))
}

fn database_codes(report: &DoctorOutcome) -> Vec<&'static str> {
    report
        .findings
        .iter()
        .map(|finding| finding.code)
        .filter(|code| code.starts_with("memory.") || code.ends_with(".db_missing"))
        .collect()
}

#[test]
fn doctor_moves_a_legacy_graph_and_reports_nothing_about_the_databases() {
    let (_guard, root, layout) = initialised_hall();
    legacy_graph_at(&layout);

    let report = doctor(&Ctx::new(root)).unwrap();

    assert!(
        database_codes(&report.value).is_empty(),
        "{:?}",
        report.value.findings
    );
    let graph = GraphDb::open_read_only(layout.graph_db().as_std_path()).unwrap();
    assert!(graph.get_repo("legacy").unwrap().is_some());
    let memory = MemoryDb::inspect(layout.memory_db().as_std_path()).unwrap();
    assert_eq!(memory.application_id, APPLICATION_ID);
}

#[test]
fn doctor_names_a_legacy_graph_another_process_holds_open() {
    let (_guard, root, layout) = initialised_hall();
    legacy_graph_at(&layout);
    let holder = rusqlite::Connection::open(layout.memory_db().as_std_path()).unwrap();
    let _: i64 = holder
        .query_row("SELECT count(*) FROM files", [], |row| row.get(0))
        .unwrap();

    let report = doctor(&Ctx::new(root)).unwrap();

    let busy = finding(&report.value, "memory.split_busy");
    assert!(
        busy.fix.action.contains("older `ivar`"),
        "{}",
        busy.fix.action
    );
    assert!(!layout.graph_db().as_std_path().exists());
    drop(holder);
}

#[test]
fn doctor_names_a_missing_graph_database_when_the_graph_mcp_is_registered() {
    let (_guard, root, layout) = initialised_hall();
    drop(MemoryDb::open(layout.memory_db().as_std_path()).unwrap());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let graph_server = McpServerDef::new("graph", "local")
        .command("ivar")
        .args(vec!["graph".to_owned(), "mcp".to_owned()]);
    Manifest::write(
        &layout,
        &manifest.with_mcp_servers(vec![graph_server]).unwrap(),
    )
    .unwrap();

    let report = doctor(&Ctx::new(root)).unwrap();

    let missing = finding(&report.value, "graph.db_missing");
    assert!(
        missing.fix.action.contains("ivar graph index"),
        "{}",
        missing.fix.action
    );
}

#[test]
fn doctor_says_nothing_about_a_graph_database_a_hall_never_built() {
    let (_guard, root, _layout) = initialised_hall();

    let report = doctor(&Ctx::new(root)).unwrap();

    assert!(
        database_codes(&report.value).is_empty(),
        "{:?}",
        report.value.findings
    );
}

#[test]
fn doctor_names_a_missing_memory_database_next_to_a_graph() {
    let (_guard, root, layout) = initialised_hall();
    drop(GraphDb::open(layout.graph_db().as_std_path()).unwrap());

    let report = doctor(&Ctx::new(root)).unwrap();

    let missing = finding(&report.value, "memory.db_missing");
    assert!(
        missing.fix.action.contains("ivar memory status"),
        "{}",
        missing.fix.action
    );
    assert!(
        !layout.memory_db().as_std_path().exists(),
        "doctor must not create it"
    );
}

#[test]
fn doctor_names_a_corrupt_memory_database() {
    let (_guard, root, layout) = initialised_hall();
    drop(GraphDb::open(layout.graph_db().as_std_path()).unwrap());
    std::fs::write(
        layout.memory_db(),
        b"not a sqlite database, just junk bytes",
    )
    .unwrap();

    let report = doctor(&Ctx::new(root)).unwrap();

    let corrupt = finding(&report.value, "memory.db_corrupt");
    assert!(
        corrupt.fix.action.contains("ivar memory clean"),
        "{}",
        corrupt.fix.action
    );
}

fn damaged_fts_hall(tables: &[&str]) -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root, layout) = initialised_hall();
    drop(GraphDb::open(layout.graph_db().as_std_path()).unwrap());
    let memory = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    for n in 0..50 {
        memory
            .conn()
            .execute(
                "INSERT INTO observations
                   (event_id, source_event, occurred_at, session_id, native_session_id, provider,
                    ivar_version, feature, parent_feature, repo, origin, importance, attempt_id, body)
                 VALUES (?1, 'session.prompted', '2026-01-01T00:00:00Z', 's', '', '', '', '', '', '', 'user', 1, '', ?2)",
                rusqlite::params![format!("e{n}"), format!("body {n} words")],
            )
            .unwrap();
    }
    memory
        .conn()
        .execute_batch(
            "INSERT INTO pages_fts (rowid, title, tags, body) VALUES (1, 'a', 'b', 'c d e');",
        )
        .unwrap();
    for table in tables {
        memory
            .conn()
            .execute_batch(&format!(
                "UPDATE {table}_data SET block = x'0102030405'
                 WHERE id = (SELECT max(id) FROM {table}_data)"
            ))
            .unwrap();
    }
    drop(memory);
    (guard, root)
}

#[test]
fn doctor_names_a_damaged_fts_index_as_repairable() {
    let (_guard, root) = damaged_fts_hall(&["observations_fts"]);

    let report = doctor(&Ctx::new(root)).unwrap();

    let fts = finding(&report.value, "memory.fts_corrupt");
    assert!(
        fts.fix.action.contains("ivar memory repair"),
        "{}",
        fts.fix.action
    );
    assert!(
        report
            .value
            .findings
            .iter()
            .all(|f| f.code != "memory.db_corrupt"),
        "{:?}",
        report.value.findings
    );
}

#[test]
fn doctor_names_two_damaged_fts_indexes_in_one_finding() {
    let (_guard, root) = damaged_fts_hall(&["observations_fts", "pages_fts"]);

    let report = doctor(&Ctx::new(root)).unwrap();

    let fts = finding(&report.value, "memory.fts_corrupt");
    assert!(fts.message.contains("observations_fts"), "{}", fts.message);
    assert!(fts.message.contains("pages_fts"), "{}", fts.message);
    assert_eq!(
        report
            .value
            .findings
            .iter()
            .filter(|f| f.code == "memory.fts_corrupt")
            .count(),
        1
    );
}

#[test]
fn classifier_sends_anything_but_schema_fts_rows_to_corrupt() {
    let fts = |t: &str| format!("malformed inverted index for FTS5 table main.{t}");
    assert_eq!(classify_quick_check(&["ok".to_owned()]), Verdict::Ok);
    assert_eq!(
        classify_quick_check(&[fts("pages_fts"), fts("pages_fts")]),
        Verdict::Fts(vec!["pages_fts"])
    );
    assert_eq!(
        classify_quick_check(&[fts("pages_fts"), "row 3 missing from index x".to_owned()]),
        Verdict::Corrupt
    );
    assert_eq!(classify_quick_check(&[fts("other_fts")]), Verdict::Corrupt);
}

#[test]
fn doctor_corrupt_text_warns_that_clean_deletes_observations() {
    let (_guard, root, layout) = initialised_hall();
    drop(GraphDb::open(layout.graph_db().as_std_path()).unwrap());
    std::fs::write(
        layout.memory_db(),
        b"not a sqlite database, just junk bytes",
    )
    .unwrap();

    let report = doctor(&Ctx::new(root)).unwrap();

    let corrupt = finding(&report.value, "memory.db_corrupt");
    assert!(corrupt.fix.action.contains("deletes every observation"));
}

#[test]
fn doctor_names_a_memory_schema_newer_than_this_build() {
    let (_guard, root, layout) = initialised_hall();
    drop(GraphDb::open(layout.graph_db().as_std_path()).unwrap());
    let memory = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    memory
        .conn()
        .execute_batch(&format!(
            "UPDATE memory_schema SET version = {};",
            MEMORY_SCHEMA_VERSION + 1
        ))
        .unwrap();
    drop(memory);

    let report = doctor(&Ctx::new(root)).unwrap();

    let newer = finding(&report.value, "memory.schema_newer");
    assert!(
        newer.fix.action.contains("ivar upgrade"),
        "{}",
        newer.fix.action
    );
}

#[test]
fn doctor_names_a_memory_database_an_older_ivar_polluted_and_leaves_it_alone() {
    let (_guard, root, layout) = initialised_hall();
    drop(GraphDb::open(layout.graph_db().as_std_path()).unwrap());
    drop(MemoryDb::open(layout.memory_db().as_std_path()).unwrap());
    drop(GraphDb::open(layout.memory_db().as_std_path()).unwrap());

    let report = doctor(&Ctx::new(root)).unwrap();

    let polluted = finding(&report.value, "memory.db_polluted");
    assert!(
        polluted.fix.action.contains("ivar memory status"),
        "{}",
        polluted.fix.action
    );
    assert!(
        MemoryDb::inspect(layout.memory_db().as_std_path())
            .unwrap()
            .polluted
    );
}

#[test]
fn doctor_names_a_newer_memory_schema_with_extra_tables_as_newer_not_polluted() {
    let (_guard, root, layout) = initialised_hall();
    drop(GraphDb::open(layout.graph_db().as_std_path()).unwrap());
    let memory = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    memory
        .conn()
        .execute_batch(&format!(
            "UPDATE memory_schema SET version = {}; CREATE TABLE v2_pages (id TEXT);",
            MEMORY_SCHEMA_VERSION + 1
        ))
        .unwrap();
    drop(memory);

    let report = doctor(&Ctx::new(root)).unwrap();

    assert_eq!(database_codes(&report.value), vec!["memory.schema_newer"]);
}

/// The memory database's files: the graph checks that run beside it are not
/// part of this change.
fn tree(layout: &Layout) -> Vec<(String, u64)> {
    let mut files: Vec<_> = std::fs::read_dir(layout.root().join(".ivar"))
        .unwrap()
        .flatten()
        .map(|entry| {
            (
                entry.file_name().to_string_lossy().into_owned(),
                entry.metadata().unwrap().len(),
            )
        })
        .filter(|(name, _)| name.starts_with("memory.db"))
        .collect();
    files.sort();
    files
}

#[test]
fn doctor_reads_a_sound_memory_database_in_a_read_only_ivar_dir_without_calling_it_corrupt() {
    use std::os::unix::fs::PermissionsExt;

    let (_guard, root, layout) = initialised_hall();
    drop(GraphDb::open(layout.graph_db().as_std_path()).unwrap());
    drop(MemoryDb::open(layout.memory_db().as_std_path()).unwrap());
    let before = tree(&layout);
    let ivar_dir = layout.root().join(".ivar");
    let restore = std::fs::metadata(&ivar_dir).unwrap().permissions();
    std::fs::set_permissions(&ivar_dir, std::fs::Permissions::from_mode(0o555)).unwrap();

    let report = doctor(&Ctx::new(root)).unwrap();

    std::fs::set_permissions(&ivar_dir, restore).unwrap();
    assert!(
        database_codes(&report.value).is_empty(),
        "{:?}",
        report.value.findings
    );
    assert_eq!(tree(&layout), before, "doctor must not leave a file behind");
}

#[test]
fn operational_errors_are_inconclusive() {
    use super::{Check, classify_error};
    use rusqlite::ffi;
    for code in [
        ffi::SQLITE_BUSY,
        ffi::SQLITE_LOCKED,
        ffi::SQLITE_READONLY,
        ffi::SQLITE_CANTOPEN,
        ffi::SQLITE_IOERR,
    ] {
        let error = rusqlite::Error::SqliteFailure(ffi::Error::new(code), None);
        assert!(
            matches!(classify_error(&error.into()), Check::NotChecked(_)),
            "{code}"
        );
    }
    for code in [ffi::SQLITE_CORRUPT, ffi::SQLITE_NOTADB] {
        let error = rusqlite::Error::SqliteFailure(ffi::Error::new(code), None);
        assert!(
            matches!(classify_error(&error.into()), Check::Corrupt(_)),
            "{code}"
        );
    }
}

#[test]
fn checkpoint_after_immutable_header_read_is_confirmed() {
    use super::{Check, check_rows, diagnose_result, quick_check};
    use crate::store::memory::db::open_for_reading;
    let (_guard, _root, layout) = initialised_hall();
    let path = layout.memory_db();
    drop(MemoryDb::open(path.as_std_path()).unwrap());
    let inspection = MemoryDb::inspect(path.as_std_path()).unwrap();
    let reader = open_for_reading(path.as_std_path()).unwrap();
    let writer = rusqlite::Connection::open(path.as_std_path()).unwrap();
    writer.execute_batch("BEGIN; INSERT INTO observations (event_id, source_event, occurred_at, session_id, native_session_id, provider, ivar_version, feature, parent_feature, repo, origin, importance, attempt_id, body) WITH RECURSIVE nums(value) AS (VALUES(1) UNION ALL SELECT value+1 FROM nums WHERE value < 100) SELECT 'event-' || value, 'session.prompted', '2026-01-01', 's', '', '', '', '', '', '', 'user', 1, '', hex(randomblob(2048)) FROM nums; COMMIT; PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
    let initial = match quick_check(&reader) {
        Ok(rows) => check_rows(inspection, &rows),
        Err(error) => super::classify_error(&error.into()),
    };
    assert!(matches!(initial, Check::Corrupt(_)), "{initial:?}");
    drop(reader);
    assert!(diagnose_result(&path, initial).is_none());
}

#[test]
fn confirmation_failure_is_inconclusive() {
    use super::{Check, diagnose_result};
    let (_guard, _root, layout) = initialised_hall();
    let finding =
        diagnose_result(&layout.memory_db(), Check::Corrupt("suspect".to_owned())).unwrap();
    assert_eq!(finding.code, "memory.db_not_checked");
    assert!(!finding.fix.action.contains("memory clean"));
}

#[test]
fn inspection_suspicion_is_discarded_after_healthy_confirmation() {
    use super::{Check, diagnose_result};
    let (_guard, _root, layout) = initialised_hall();
    drop(MemoryDb::open(layout.memory_db().as_std_path()).unwrap());
    let error = crate::store::memory::db::MemoryDbError::ForeignApplication { found: 0 };
    assert!(diagnose_result(&layout.memory_db(), super::classify_error(&error)).is_none());
    assert!(matches!(
        super::confirm_check(layout.memory_db().as_std_path()),
        Check::Healthy(_)
    ));
}

#[test]
fn persistent_structural_damage_is_confirmed() {
    use std::io::{Seek, SeekFrom, Write};
    let (_guard, _root, layout) = initialised_hall();
    let path = layout.memory_db();
    drop(MemoryDb::open(path.as_std_path()).unwrap());
    let mut file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.seek(SeekFrom::Start(100)).unwrap();
    file.write_all(&[0]).unwrap();
    drop(file);
    let finding = super::memory_db_diagnosis(&path).unwrap();
    assert_eq!(finding.code, "memory.db_corrupt");
    assert!(finding.fix.action.contains("deletes every observation"));
}

#[test]
fn persistent_schema_inspection_failures_are_confirmed() {
    for damage in [
        "DELETE FROM memory_schema",
        "DROP TABLE memory_schema; CREATE TABLE memory_schema (other INTEGER)",
    ] {
        let (_guard, _root, layout) = initialised_hall();
        let path = layout.memory_db();
        drop(MemoryDb::open(path.as_std_path()).unwrap());
        let conn = rusqlite::Connection::open(path.as_std_path()).unwrap();
        conn.execute_batch(damage).unwrap();
        drop(conn);
        let finding = super::memory_db_diagnosis(&path).unwrap();
        assert_eq!(finding.code, "memory.db_corrupt", "{damage}");
    }
}

#[test]
fn schema_inspection_suspicion_is_discarded_after_healthy_confirmation() {
    let (_guard, _root, layout) = initialised_hall();
    let path = layout.memory_db();
    drop(MemoryDb::open(path.as_std_path()).unwrap());
    let error =
        rusqlite::Error::InvalidColumnType(0, "version".into(), rusqlite::types::Type::Null);
    let initial = super::classify_inspection_error(&error.into());
    assert!(matches!(initial, super::Check::Corrupt(_)));
    assert!(super::diagnose_result(&path, initial).is_none());
}
