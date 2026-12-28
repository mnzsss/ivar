#![allow(clippy::unwrap_used)]

use std::path::PathBuf;

use rusqlite::Connection;

use super::*;
use crate::store::memory::schema;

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
fn a_schema_13_database_opens_at_14_with_a_stemmed_page_index() {
    let (_dir, path) = schema_13_with_a_page();

    let db = MemoryDb::open(&path).unwrap();

    assert_eq!(db.schema_version().unwrap(), 14);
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
