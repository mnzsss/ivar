#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use crate::store::memory::db::MemoryDb;

fn key(code: &str) -> Key {
    Key {
        code: code.to_owned(),
        subject: "s".to_owned(),
        evidence: "e".to_owned(),
    }
}

fn run(at: &str) -> Run {
    Run {
        id: 0,
        at: at.to_owned(),
        manifest_hash: "h".to_owned(),
        ivar_version: "1.0.0".to_owned(),
    }
}

fn save(db: &mut MemoryDb, at: &str, codes: &[&str], cutoff: &str) -> i64 {
    let keys: Vec<Key> = codes.iter().map(|c| key(c)).collect();
    let recorded: Vec<Recorded<'_>> = keys
        .iter()
        .map(|key| Recorded {
            key,
            severity: "warning",
        })
        .collect();
    record(db.conn_mut(), &run(at), &recorded, cutoff).unwrap()
}

#[test]
fn a_run_loads_back_by_last_id_and_date() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = MemoryDb::open(&dir.path().join("memory.db")).unwrap();
    let cutoff = "2000-01-01T00:00:00Z";
    let first = save(&mut db, "2026-01-01T10:00:00Z", &["a", "b"], cutoff);
    let second = save(&mut db, "2026-01-03T10:00:00Z", &["b"], cutoff);

    let (last, keys) = load(db.conn(), &Baseline::Last).unwrap().unwrap();
    assert_eq!((last.id, keys), (second, vec![key("b")]));

    let (by_id, keys) = load(db.conn(), &Baseline::Run(first)).unwrap().unwrap();
    assert_eq!(
        (by_id.ivar_version.as_str(), keys),
        ("1.0.0", vec![key("a"), key("b")])
    );

    let (dated, _) = load(db.conn(), &Baseline::Date("2026-01-02".to_owned()))
        .unwrap()
        .unwrap();
    assert_eq!(dated.id, first);
    assert!(
        load(db.conn(), &Baseline::Date("2025-12-31".to_owned()))
            .unwrap()
            .is_none()
    );
    assert!(load(db.conn(), &Baseline::Run(99)).unwrap().is_none());
}

#[test]
fn runs_older_than_the_cutoff_are_dropped_with_their_findings() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = MemoryDb::open(&dir.path().join("memory.db")).unwrap();
    let old = save(
        &mut db,
        "2026-01-01T00:00:00Z",
        &["a"],
        "2000-01-01T00:00:00Z",
    );

    save(
        &mut db,
        "2026-06-01T00:00:00Z",
        &["b"],
        "2026-03-01T00:00:00Z",
    );

    assert!(load(db.conn(), &Baseline::Run(old)).unwrap().is_none());
    let left: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM findings_history", [], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 1);
}
