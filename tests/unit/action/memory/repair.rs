#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::action::Ctx;
use crate::action::hall::doctor;
use crate::action::memory::repair::repair;
use crate::store::layout::Layout;
use crate::store::memory::db::MemoryDb;
use crate::test_support::seeded_hall;

fn count(db: &MemoryDb) -> i64 {
    db.conn()
        .query_row("SELECT count(*) FROM observations", [], |row| row.get(0))
        .unwrap()
}

fn hall_with_observations() -> (tempfile::TempDir, camino::Utf8PathBuf, Layout) {
    let (guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let db = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    for n in 0..50 {
        db.conn()
            .execute(
                "INSERT INTO observations
                   (event_id, source_event, occurred_at, session_id, native_session_id, provider,
                    ivar_version, feature, parent_feature, repo, origin, importance, attempt_id, body)
                 VALUES (?1, 'session.prompted', strftime('%Y-%m-%dT%H:%M:%SZ','now'), 's', '', '', '', '', '', '', 'user', 1, '', ?2)",
                rusqlite::params![format!("e{n}"), format!("body number {n} with some words")],
            )
            .unwrap();
    }
    drop(db);
    (guard, root, layout)
}

#[test]
fn repair_rebuilds_a_damaged_index_and_keeps_every_observation() {
    let (_guard, root, layout) = hall_with_observations();
    let db = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    db.conn()
        .execute_batch(
            "UPDATE observations_fts_data SET block = x'0102030405'
             WHERE id = (SELECT max(id) FROM observations_fts_data)",
        )
        .unwrap();
    drop(db);

    let report = repair(&Ctx::new(root.clone())).unwrap();

    assert_eq!(report.value.verdict, "ok");
    let db = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    assert_eq!(count(&db), 50);
    drop(db);
    let findings = doctor(&Ctx::new(root)).unwrap().value.findings;
    assert!(
        findings.iter().all(|f| !f.code.starts_with("memory.")),
        "{findings:?}"
    );
}

#[test]
fn repair_on_a_sound_database_succeeds_and_changes_nothing() {
    let (_guard, root, layout) = hall_with_observations();

    let report = repair(&Ctx::new(root)).unwrap();

    assert_eq!(report.value.verdict, "ok");
    assert_eq!(report.value.rebuilt.len(), 3);
    let db = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    assert_eq!(count(&db), 50);
}

#[test]
fn repair_fails_when_the_database_cannot_be_opened() {
    let (_guard, root, layout) = hall_with_observations();
    std::fs::write(
        layout.memory_db().as_std_path(),
        b"this is not a sqlite database, only text padding it out to a header",
    )
    .unwrap();

    let failure = repair(&Ctx::new(root)).unwrap_err();

    assert_eq!(failure.code, "memory.repair_failed");
}
