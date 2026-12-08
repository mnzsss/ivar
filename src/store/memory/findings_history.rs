//! What each `ivar doctor` run reported, in `memory.db` (ADR 0014): codes,
//! subjects, severities and an evidence hash, never content. Runs are kept for
//! [`RETENTION_DAYS`].

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::domain::context::diagnosis::Key;

/// How long a run is kept.
pub const RETENTION_DAYS: u64 = 90;

/// One recorded run.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Run {
    pub id: i64,
    /// RFC 3339, fixed width.
    pub at: String,
    /// Hash of the hall's `ivar.json` when the run happened.
    pub manifest_hash: String,
    pub ivar_version: String,
}

/// A finding as a run recorded it.
#[derive(Debug)]
pub struct Recorded<'a> {
    pub key: &'a Key,
    pub severity: &'a str,
}

/// Record a run and its findings, then drop the runs older than `cutoff`
/// (RFC 3339). Returns the new run's id.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn record(
    conn: &mut Connection,
    run: &Run,
    findings: &[Recorded<'_>],
    cutoff: &str,
) -> rusqlite::Result<i64> {
    let tx = Transaction::new(conn, TransactionBehavior::Immediate)?;
    tx.execute(
        "INSERT INTO findings_runs (at, manifest_hash, ivar_version) VALUES (?1, ?2, ?3)",
        params![run.at, run.manifest_hash, run.ivar_version],
    )?;
    let id = tx.last_insert_rowid();
    {
        let mut insert = tx.prepare(
            "INSERT OR IGNORE INTO findings_history
             (run_id, code, subject, evidence_hash, severity) VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for f in findings {
            insert.execute(params![
                id,
                f.key.code,
                f.key.subject,
                f.key.evidence,
                f.severity
            ])?;
        }
    }
    tx.execute(
        "DELETE FROM findings_history WHERE run_id IN (SELECT id FROM findings_runs WHERE at < ?1)",
        [cutoff],
    )?;
    tx.execute("DELETE FROM findings_runs WHERE at < ?1", [cutoff])?;
    tx.commit()?;
    Ok(id)
}

/// How a baseline run is named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Baseline {
    /// The most recent run.
    Last,
    /// A run by its id.
    Run(i64),
    /// The last run at or before the end of this `YYYY-MM-DD` day.
    Date(String),
}

/// The run `baseline` names, and its findings.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn load(conn: &Connection, baseline: &Baseline) -> rusqlite::Result<Option<(Run, Vec<Key>)>> {
    let columns = "SELECT id, at, manifest_hash, ivar_version FROM findings_runs";
    let map = |row: &rusqlite::Row<'_>| {
        Ok(Run {
            id: row.get(0)?,
            at: row.get(1)?,
            manifest_hash: row.get(2)?,
            ivar_version: row.get(3)?,
        })
    };
    let run = match baseline {
        Baseline::Last => conn
            .query_row(&format!("{columns} ORDER BY id DESC LIMIT 1"), [], map)
            .optional()?,
        Baseline::Run(id) => conn
            .query_row(&format!("{columns} WHERE id = ?1"), [id], map)
            .optional()?,
        Baseline::Date(day) => conn
            .query_row(
                &format!("{columns} WHERE at <= ?1 ORDER BY id DESC LIMIT 1"),
                [format!("{day}T23:59:59Z")],
                map,
            )
            .optional()?,
    };
    let Some(run) = run else {
        return Ok(None);
    };
    let mut stmt = conn.prepare(
        "SELECT code, subject, evidence_hash FROM findings_history
         WHERE run_id = ?1 ORDER BY code, subject, evidence_hash",
    )?;
    let keys = stmt
        .query_map([run.id], |row| {
            Ok(Key {
                code: row.get(0)?,
                subject: row.get(1)?,
                evidence: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Some((run, keys)))
}

#[cfg(test)]
#[path = "../../../tests/unit/store/memory/findings_history.rs"]
mod tests;
