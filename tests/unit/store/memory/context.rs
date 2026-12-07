//! Unit tests for `crate::store::memory::context`.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::path::PathBuf;

use super::*;
use crate::store::memory::db::MemoryDb;

fn database() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("memory.db");
    (dir, path)
}

fn header(name: Option<&str>, session: &str, at: &str) -> Header {
    Header {
        name: name.map(str::to_owned),
        session_id: session.to_owned(),
        created_at: at.to_owned(),
        model: "claude".to_owned(),
        profile_hash: "p".to_owned(),
    }
}

fn record(id: &str) -> Record {
    Record {
        id: id.to_owned(),
        part: "whole".to_owned(),
        class: "instruction".to_owned(),
        scope: "hall".to_owned(),
        hash: format!("hash-{id}"),
        bytes: 4,
        tokens: TokenRange { min: 1, max: 2 },
        basis: "b".to_owned(),
        counted: true,
    }
}

#[test]
fn a_saved_snapshot_loads_back_and_a_second_save_of_the_name_replaces_it() {
    let (_g, path) = database();
    let mut db = MemoryDb::open(&path).unwrap();
    let first = header(Some("base"), "", "2026-01-01T00:00:00Z");
    save(db.conn_mut(), &first, &[record("a"), record("b")]).unwrap();
    save(db.conn_mut(), &first, &[record("a")]).unwrap();

    let (loaded, records) = load(db.conn(), "base").unwrap().unwrap();

    assert_eq!(loaded, first);
    assert_eq!(records, [record("a")]);
    assert_eq!(known_tokens(db.conn(), "b").unwrap().len(), 1);
}

#[test]
fn retention_drops_old_automatic_snapshots_and_keeps_named_ones() {
    let (_g, path) = database();
    let mut db = MemoryDb::open(&path).unwrap();
    let old = "2026-01-01T00:00:00Z";
    save(db.conn_mut(), &header(None, "s1", old), &[record("a")]).unwrap();
    save(
        db.conn_mut(),
        &header(Some("kept"), "", old),
        &[record("a")],
    )
    .unwrap();
    let new = header(None, "s2", "2026-03-01T00:00:00Z");
    save(db.conn_mut(), &new, &[record("a")]).unwrap();

    assert_eq!(prune(db.conn(), "2026-02-01T00:00:00Z").unwrap(), 1);

    assert!(load(db.conn(), "s1").unwrap().is_none());
    assert!(load(db.conn(), "kept").unwrap().is_some());
    assert!(load(db.conn(), "s2").unwrap().is_some());
}

#[test]
fn concurrent_sessions_each_keep_a_whole_snapshot() {
    let (_g, path) = database();
    drop(MemoryDb::open(&path).unwrap());

    std::thread::scope(|scope| {
        for n in 0..4 {
            let path = &path;
            scope.spawn(move || {
                let mut db = MemoryDb::open(path).unwrap();
                let at = "2026-01-01T00:00:00Z";
                let records: Vec<Record> = (0..50).map(|i| record(&i.to_string())).collect();
                save(db.conn_mut(), &header(None, &format!("s{n}"), at), &records).unwrap();
            });
        }
    });

    let db = MemoryDb::open(&path).unwrap();
    for n in 0..4 {
        let (_, records) = load(db.conn(), &format!("s{n}")).unwrap().unwrap();
        assert_eq!(records.len(), 50);
    }
}

#[test]
fn forget_deletes_one_snapshot_or_all_with_their_rows() {
    let (_g, path) = database();
    let mut db = MemoryDb::open(&path).unwrap();
    let at = "2026-01-01T00:00:00Z";
    save(db.conn_mut(), &header(Some("a"), "", at), &[record("a")]).unwrap();
    save(db.conn_mut(), &header(None, "s1", at), &[record("b")]).unwrap();

    assert_eq!(forget(db.conn(), Some("a")).unwrap(), 1);
    assert_eq!(forget(db.conn(), None).unwrap(), 1);

    assert!(known_tokens(db.conn(), "b").unwrap().is_empty());
}
