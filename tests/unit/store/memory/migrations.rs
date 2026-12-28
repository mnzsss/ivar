#![allow(clippy::unwrap_used)]

use std::path::PathBuf;

use rusqlite::Connection;

use super::*;
use crate::domain::context::{Record, TokenRange};
use crate::store::memory::{context, schema};

/// A database as an `ivar` of schema `version` would have left it.
fn database_at(version: usize) -> (tempfile::TempDir, PathBuf) {
    let migrations = [
        schema::MIGRATION_V1,
        schema::MIGRATION_V2,
        schema::MIGRATION_V3,
        schema::MIGRATION_V4,
        schema::MIGRATION_V5,
        schema::MIGRATION_V6,
        schema::MIGRATION_V7,
        schema::MIGRATION_V8,
        schema::MIGRATION_V9,
        schema::MIGRATION_V10,
        schema::MIGRATION_V11,
        schema::MIGRATION_V12,
        schema::MIGRATION_V13,
        schema::MIGRATION_V14,
    ];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mem.sqlite");
    let conn = Connection::open(&path).unwrap();
    for migration in migrations.iter().take(version) {
        conn.execute_batch(migration).unwrap();
    }
    conn.execute_batch(&format!(
        "UPDATE memory_schema SET version = {version};
         PRAGMA user_version = {version};
         PRAGMA application_id = {APPLICATION_ID};"
    ))
    .unwrap();
    (dir, path)
}

fn matching_rows(conn: &Connection, word: &str) -> Vec<(i64, String, String, String)> {
    let mut stmt = conn
        .prepare("SELECT rowid, title, tags, body FROM pages_fts WHERE pages_fts MATCH ?1")
        .unwrap();
    stmt.query_map([word], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn schema_13_with_a_page() -> (tempfile::TempDir, PathBuf) {
    let (dir, path) = database_at(13);
    let conn = Connection::open(&path).unwrap();
    // The page has no file on disk: the migration must not need one.
    conn.execute_batch(
        "INSERT INTO pages (id, path, kind, tier, title, size, mtime_ns, content_hash, indexed_at)
           VALUES (7, 'docs/memory/gotcha/a.md', 'gotcha', 'semantic', 'T', 1, 1, 'h', 'now');
         INSERT INTO pages_fts (rowid, title, tags, body) VALUES (7, 'T', 'tag', 'was reviewed');",
    )
    .unwrap();
    assert!(matching_rows(&conn, "review").is_empty());
    (dir, path)
}

#[test]
fn a_schema_13_database_opens_with_a_stemmed_page_index() {
    let (_dir, path) = schema_13_with_a_page();

    let db = MemoryDb::open(&path).unwrap();

    assert_eq!(db.schema_version().unwrap(), MEMORY_SCHEMA_VERSION);
    assert_eq!(
        matching_rows(db.conn(), "review"),
        [(7, "T".into(), "tag".into(), "was reviewed".into())]
    );
    assert!(!MemoryDb::inspect(&path).unwrap().polluted);
}

// `ivar memory repair` is `open` followed by `rebuild_fts`.
#[test]
fn repair_works_on_a_database_migrated_from_schema_13() {
    let (_dir, path) = schema_13_with_a_page();
    let mut db = MemoryDb::open(&path).unwrap();

    assert_eq!(db.rebuild_fts().unwrap(), ["ok"]);

    assert_eq!(matching_rows(db.conn(), "review").len(), 1);
}

fn source(id: &str, hash: &str) -> Record {
    Record {
        id: id.to_owned(),
        part: "whole".to_owned(),
        class: "instruction".to_owned(),
        scope: "hall".to_owned(),
        hash: hash.to_owned(),
        bytes: 4,
        tokens: TokenRange { min: 1, max: 2 },
        basis: "b".to_owned(),
        counted: true,
    }
}

#[test]
fn a_schema_14_database_keeps_every_snapshot_and_stores_each_source_once() {
    let (_dir, path) = database_at(14);
    let base = [source("a", "ha"), source("c", "c-base")];
    let session = [source("a", "ha"), source("c", "c-s1")];
    let conn = Connection::open(&path).unwrap();
    for (id, name, session_id, records) in [(1, Some("base"), "", &base), (2, None, "s1", &session)]
    {
        conn.execute(
            "INSERT INTO context_snapshots (id, name, session_id, created_at, model, profile_hash)
             VALUES (?1, ?2, ?3, '2026-01-01T00:00:00Z', 'm', 'p')",
            rusqlite::params![id, name, session_id],
        )
        .unwrap();
        for r in records {
            conn.execute(
                "INSERT INTO context_snapshot_sources VALUES
                 (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                rusqlite::params![
                    id,
                    r.id,
                    r.part,
                    r.class,
                    r.scope,
                    r.hash,
                    r.bytes,
                    r.tokens.min,
                    r.tokens.max,
                    r.basis,
                    r.counted
                ],
            )
            .unwrap();
        }
    }
    drop(conn);

    let db = MemoryDb::open(&path).unwrap();

    assert_eq!(db.schema_version().unwrap(), 15);
    assert_eq!(context::load(db.conn(), "base").unwrap().unwrap().1, base);
    assert_eq!(context::load(db.conn(), "s1").unwrap().unwrap().1, session);
    let count = |sql: &str| {
        db.conn()
            .query_row(sql, [], |row| row.get::<_, i64>(0))
            .unwrap()
    };
    assert_eq!(count("SELECT COUNT(*) FROM context_sources"), 3);
    assert_eq!(count("SELECT COUNT(*) FROM context_snapshot_links"), 4);
    assert_eq!(
        count("SELECT COUNT(*) FROM sqlite_master WHERE name LIKE 'context_snapshot_sources%'"),
        0
    );
    assert!(!MemoryDb::inspect(&path).unwrap().polluted);
}
