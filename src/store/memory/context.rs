//! Context snapshots in `memory.db` (ADR 0014): ids, hashes and counts, never
//! content.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::domain::context::{Record, TokenRange};

/// How long an automatic snapshot is kept.
pub const SNAPSHOT_RETENTION_DAYS: u64 = 30;

// Each distinct source is stored once and the snapshots link to it: most of a
// new snapshot repeats the previous one.
pub(super) const MIGRATION_V15: &str = "
CREATE TABLE context_sources (
    id         INTEGER PRIMARY KEY,
    source_id  TEXT NOT NULL,
    part       TEXT NOT NULL,
    class      TEXT NOT NULL,
    scope      TEXT NOT NULL,
    hash       TEXT NOT NULL,
    bytes      INTEGER NOT NULL,
    tokens_min INTEGER NOT NULL,
    tokens_max INTEGER NOT NULL,
    basis      TEXT NOT NULL,
    counted    INTEGER NOT NULL,
    UNIQUE (source_id, part, class, scope, hash, bytes, tokens_min, tokens_max, basis, counted)
);
CREATE INDEX context_sources_hash ON context_sources (hash, basis);
CREATE TABLE context_snapshot_links (
    snapshot_id       INTEGER NOT NULL REFERENCES context_snapshots (id) ON DELETE CASCADE,
    context_source_id INTEGER NOT NULL,
    PRIMARY KEY (snapshot_id, context_source_id)
) WITHOUT ROWID;
INSERT INTO context_sources
    (source_id, part, class, scope, hash, bytes, tokens_min, tokens_max, basis, counted)
SELECT DISTINCT source_id, part, class, scope, hash, bytes, tokens_min, tokens_max, basis, counted
  FROM context_snapshot_sources;
INSERT INTO context_snapshot_links (snapshot_id, context_source_id)
SELECT o.snapshot_id, s.id
  FROM context_snapshot_sources o
  JOIN context_sources s
    ON s.source_id = o.source_id AND s.part = o.part AND s.class = o.class
   AND s.scope = o.scope AND s.hash = o.hash AND s.bytes = o.bytes
   AND s.tokens_min = o.tokens_min AND s.tokens_max = o.tokens_max
   AND s.basis = o.basis AND s.counted = o.counted;
DROP TABLE context_snapshot_sources;
";

/// What identifies a snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// `None` for the automatic snapshot of a session.
    pub name: Option<String>,
    pub session_id: String,
    /// RFC 3339, fixed width.
    pub created_at: String,
    pub model: String,
    pub profile_hash: String,
}

/// Save a snapshot, replacing the one of the same name, or the automatic one of
/// the same session.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn save(conn: &mut Connection, header: &Header, records: &[Record]) -> rusqlite::Result<()> {
    // Immediate: two sessions starting at once queue instead of deadlocking.
    let tx = Transaction::new(conn, TransactionBehavior::Immediate)?;
    let replaced = match &header.name {
        Some(name) => tx.execute("DELETE FROM context_snapshots WHERE name = ?1", [name])?,
        None => tx.execute(
            "DELETE FROM context_snapshots WHERE name IS NULL AND session_id = ?1",
            [&header.session_id],
        )?,
    };
    tx.execute(
        "INSERT INTO context_snapshots (name, session_id, created_at, model, profile_hash)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            header.name,
            header.session_id,
            header.created_at,
            header.model,
            header.profile_hash
        ],
    )?;
    let id = tx.last_insert_rowid();
    {
        // One row per (`source_id`, `part`): the last record of a repeated one wins.
        let latest: HashMap<(&str, &str), &Record> = records
            .iter()
            .map(|r| ((r.id.as_str(), r.part.as_str()), r))
            .collect();
        let mut insert = tx.prepare(
            "INSERT OR IGNORE INTO context_sources
             (source_id, part, class, scope, hash, bytes, tokens_min, tokens_max, basis, counted)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )?;
        // The id of an ignored insert is not reported, so it is looked up.
        let mut link = tx.prepare(
            "INSERT INTO context_snapshot_links (snapshot_id, context_source_id)
             SELECT ?11, id FROM context_sources
              WHERE source_id = ?1 AND part = ?2 AND class = ?3 AND scope = ?4 AND hash = ?5
                AND bytes = ?6 AND tokens_min = ?7 AND tokens_max = ?8 AND basis = ?9
                AND counted = ?10",
        )?;
        for r in latest.into_values() {
            let source = params![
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
            ];
            insert.execute(source)?;
            link.execute(params![
                r.id,
                r.part,
                r.class,
                r.scope,
                r.hash,
                r.bytes,
                r.tokens.min,
                r.tokens.max,
                r.basis,
                r.counted,
                id
            ])?;
        }
    }
    // Both scans are too costly to run under the write lock for nothing.
    if replaced > 0 {
        delete_orphan_sources(&tx)?;
    }
    tx.commit()
}

/// Delete the sources no snapshot links to.
fn delete_orphan_sources(conn: &Connection) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM context_sources
          WHERE id NOT IN (SELECT context_source_id FROM context_snapshot_links)",
        [],
    )
}

/// The snapshot named `reference`, else the automatic one of that session.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn load(conn: &Connection, reference: &str) -> rusqlite::Result<Option<(Header, Vec<Record>)>> {
    let found = conn
        .query_row(
            "SELECT id, name, session_id, created_at, model, profile_hash FROM context_snapshots
             WHERE name = ?1 OR (name IS NULL AND session_id = ?1)
             ORDER BY name IS NULL LIMIT 1",
            [reference],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    Header {
                        name: row.get(1)?,
                        session_id: row.get(2)?,
                        created_at: row.get(3)?,
                        model: row.get(4)?,
                        profile_hash: row.get(5)?,
                    },
                ))
            },
        )
        .optional()?;
    let Some((id, header)) = found else {
        return Ok(None);
    };
    let mut stmt = conn.prepare(
        "SELECT source_id, part, class, scope, hash, bytes, tokens_min, tokens_max, basis, counted
         FROM context_snapshot_links l JOIN context_sources s ON s.id = l.context_source_id
         WHERE l.snapshot_id = ?1 ORDER BY source_id, part",
    )?;
    let records = stmt
        .query_map([id], |row| {
            Ok(Record {
                id: row.get(0)?,
                part: row.get(1)?,
                class: row.get(2)?,
                scope: row.get(3)?,
                hash: row.get(4)?,
                bytes: row.get(5)?,
                tokens: TokenRange {
                    min: row.get(6)?,
                    max: row.get(7)?,
                },
                basis: row.get(8)?,
                counted: row.get(9)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Some((header, records)))
}

/// Every token count already stored for `basis`, by content hash.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn known_tokens(
    conn: &Connection,
    basis: &str,
) -> rusqlite::Result<HashMap<String, TokenRange>> {
    let mut stmt =
        conn.prepare("SELECT hash, tokens_min, tokens_max FROM context_sources WHERE basis = ?1")?;
    let rows = stmt.query_map([basis], |row| {
        Ok((
            row.get(0)?,
            TokenRange {
                min: row.get(1)?,
                max: row.get(2)?,
            },
        ))
    })?;
    rows.collect()
}

/// The stored count of one content hash on `basis`.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn tokens_for(
    conn: &Connection,
    hash: &str,
    basis: &str,
) -> rusqlite::Result<Option<TokenRange>> {
    conn.query_row(
        "SELECT tokens_min, tokens_max FROM context_sources
         WHERE hash = ?1 AND basis = ?2 LIMIT 1",
        [hash, basis],
        |row| {
            Ok(TokenRange {
                min: row.get(0)?,
                max: row.get(1)?,
            })
        },
    )
    .optional()
}

/// Delete the automatic snapshots taken before `cutoff`, and the sources only
/// they linked to.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn prune(conn: &Connection, cutoff: &str) -> rusqlite::Result<usize> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let pruned = tx.execute(
        "DELETE FROM context_snapshots WHERE name IS NULL AND created_at < ?1",
        [cutoff],
    )?;
    if pruned > 0 {
        delete_orphan_sources(&tx)?;
    }
    tx.commit()?;
    Ok(pruned)
}

/// Delete the snapshot named or keyed `reference`, or every snapshot, and the
/// sources nothing else links to.
///
/// No transaction is opened here: the caller already holds one, and a second
/// `BEGIN` would fail.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn forget(conn: &Connection, reference: Option<&str>) -> rusqlite::Result<usize> {
    let forgotten = match reference {
        Some(reference) => conn.execute(
            "DELETE FROM context_snapshots WHERE name = ?1 OR (name IS NULL AND session_id = ?1)",
            [reference],
        ),
        None => conn.execute("DELETE FROM context_snapshots", []),
    }?;
    delete_orphan_sources(conn)?;
    Ok(forgotten)
}

#[cfg(test)]
#[path = "../../../tests/unit/store/memory/context.rs"]
mod tests;
