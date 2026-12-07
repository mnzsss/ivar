//! Context snapshots in `memory.db` (ADR 0014): ids, hashes and counts, never
//! content.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::domain::context::{Record, TokenRange};

/// How long an automatic snapshot is kept.
pub const SNAPSHOT_RETENTION_DAYS: u64 = 30;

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
    match &header.name {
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
        let mut insert = tx.prepare(
            "INSERT OR REPLACE INTO context_snapshot_sources
             (snapshot_id, source_id, part, class, scope, hash, bytes, tokens_min, tokens_max, basis, counted)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        )?;
        for r in records {
            insert.execute(params![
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
            ])?;
        }
    }
    tx.commit()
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
         FROM context_snapshot_sources WHERE snapshot_id = ?1 ORDER BY source_id, part",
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
    let mut stmt = conn.prepare(
        "SELECT hash, tokens_min, tokens_max FROM context_snapshot_sources WHERE basis = ?1",
    )?;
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
        "SELECT tokens_min, tokens_max FROM context_snapshot_sources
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

/// Delete the automatic snapshots taken before `cutoff`.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn prune(conn: &Connection, cutoff: &str) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM context_snapshots WHERE name IS NULL AND created_at < ?1",
        [cutoff],
    )
}

/// Delete the snapshot named or keyed `reference`, or every snapshot.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn forget(conn: &Connection, reference: Option<&str>) -> rusqlite::Result<usize> {
    match reference {
        Some(reference) => conn.execute(
            "DELETE FROM context_snapshots WHERE name = ?1 OR (name IS NULL AND session_id = ?1)",
            [reference],
        ),
        None => conn.execute("DELETE FROM context_snapshots", []),
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/store/memory/context.rs"]
mod tests;
