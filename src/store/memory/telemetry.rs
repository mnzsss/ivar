//! The telemetry imported from harness logs: counts, never content.

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::domain::context::TokenRange;
use crate::domain::context::gateway::OMNIROUTER;
use crate::domain::context::usage::Request;

/// How long an imported session is kept.
pub const TELEMETRY_RETENTION_DAYS: u64 = 30;

/// One session of one harness. A `None` was not reported: it is never zero.
#[derive(Debug, Clone, PartialEq)]
pub struct Totals {
    pub harness: String,
    pub native_session_id: String,
    /// The `ivar` session; empty when the harness ran outside one.
    pub session_id: String,
    pub harness_version: Option<String>,
    pub host: Option<String>,
    pub requests: u64,
    pub input: u64,
    pub cache_read: Option<u64>,
    pub cache_write: Option<u64>,
    pub output: u64,
    pub tool_calls: Option<u64>,
    pub cost_usd: Option<f64>,
    /// `reported`, `pricing` or `unknown`.
    pub cost_source: String,
    pub pricing_version: String,
    pub lost_lines: u64,
    /// Each log file's path, size and modification time, hashed: a
    /// rewrite of the same size still changes it.
    pub log_fingerprint: String,
    /// RFC 3339, fixed width.
    pub imported_at: String,
}

/// A source the session loaded, and how that is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Load {
    pub source_id: String,
    pub observability: String,
    pub tokens: TokenRange,
}

/// Replace everything stored about one session.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn replace(
    conn: &mut Connection,
    totals: &Totals,
    requests: &[Request],
    loads: &[Load],
) -> rusqlite::Result<()> {
    replace_with_descendants(conn, totals, requests, loads, &[])
}

pub(crate) fn replace_with_descendants(
    conn: &mut Connection,
    totals: &Totals,
    requests: &[Request],
    loads: &[Load],
    descendants: &[String],
) -> rusqlite::Result<()> {
    let tx = Transaction::new(conn, TransactionBehavior::Immediate)?;
    for id in descendants {
        delete_session_rows(&tx, &totals.harness, id)?;
    }
    let key = params![totals.harness, totals.native_session_id];
    for table in [
        "context_session_totals",
        "context_requests",
        "context_loads",
    ] {
        tx.execute(
            &format!("DELETE FROM {table} WHERE harness = ?1 AND native_session_id = ?2"),
            key,
        )?;
    }
    tx.execute(
        "INSERT INTO context_session_totals VALUES
         (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
        params![
            totals.harness,
            totals.native_session_id,
            totals.session_id,
            totals.harness_version,
            totals.host,
            totals.requests,
            totals.input,
            totals.cache_read,
            totals.cache_write,
            totals.output,
            totals.tool_calls,
            totals.cost_usd,
            totals.cost_source,
            totals.pricing_version,
            totals.lost_lines,
            totals.log_fingerprint,
            totals.imported_at,
        ],
    )?;
    {
        let mut insert = tx.prepare(
            "INSERT OR REPLACE INTO context_requests VALUES
             (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        )?;
        for r in requests {
            insert.execute(params![
                totals.harness,
                totals.native_session_id,
                r.agent_id,
                r.request_id,
                r.model,
                r.at,
                r.input,
                r.cache_read,
                r.cache_write,
                r.output,
                r.tool_calls,
                r.context_window,
            ])?;
        }
        let mut insert = tx.prepare(
            "INSERT OR REPLACE INTO context_loads VALUES (?1, ?2, '', ?3, ?4, ?5, ?6, ?7)",
        )?;
        for l in loads {
            insert.execute(params![
                totals.harness,
                totals.native_session_id,
                l.source_id,
                l.observability,
                l.tokens.min,
                l.tokens.max,
                totals.imported_at,
            ])?;
        }
    }
    tx.commit()
}

/// The fingerprint the logs had when they were last imported.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn log_fingerprint(
    conn: &Connection,
    harness: &str,
    native_session_id: &str,
) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT log_fingerprint FROM context_session_totals
         WHERE harness = ?1 AND native_session_id = ?2",
        [harness, native_session_id],
        |row| row.get(0),
    )
    .optional()
}

/// The sessions whose `ivar` or harness id is `reference`; with none, the one
/// imported last.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn totals(conn: &Connection, reference: Option<&str>) -> rusqlite::Result<Vec<Totals>> {
    // A gateway is a source of its own, never one of the sessions.
    let mut stmt = conn.prepare(
        "SELECT * FROM context_session_totals
         WHERE harness <> ?2 AND (?1 IS NULL OR native_session_id = ?1 OR session_id = ?1)
         ORDER BY imported_at DESC LIMIT CASE WHEN ?1 IS NULL THEN 1 ELSE -1 END",
    )?;
    read_totals(&mut stmt, params![reference, OMNIROUTER])
}

/// The sessions one harness session id names, a gateway never among them.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn totals_for_native(
    conn: &Connection,
    native_session_id: &str,
) -> rusqlite::Result<Vec<Totals>> {
    let mut stmt = conn.prepare(
        "SELECT * FROM context_session_totals
         WHERE harness <> ?2 AND native_session_id = ?1 ORDER BY harness",
    )?;
    read_totals(&mut stmt, params![native_session_id, OMNIROUTER])
}

/// Whether a parent session's import holds requests of the subagent `agent_id`.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn subagent_counted(conn: &Connection, agent_id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM context_requests WHERE agent_id = ?1)",
        [agent_id],
        |row| row.get(0),
    )
}

/// Every session one source imported, by native id.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn totals_of(conn: &Connection, harness: &str) -> rusqlite::Result<Vec<Totals>> {
    let mut stmt = conn.prepare(
        "SELECT * FROM context_session_totals WHERE harness = ?1 ORDER BY native_session_id",
    )?;
    read_totals(&mut stmt, params![harness])
}

/// Every session imported from a harness log, the newest import first.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn all_totals(conn: &Connection) -> rusqlite::Result<Vec<Totals>> {
    // A gateway is a source of its own, as in `totals`.
    let mut stmt = conn.prepare(
        "SELECT * FROM context_session_totals WHERE harness <> ?1
         ORDER BY imported_at DESC, native_session_id",
    )?;
    read_totals(&mut stmt, params![OMNIROUTER])
}

fn read_totals(
    stmt: &mut rusqlite::Statement<'_>,
    args: impl rusqlite::Params,
) -> rusqlite::Result<Vec<Totals>> {
    let rows = stmt.query_map(args, |row| {
        Ok(Totals {
            harness: row.get(0)?,
            native_session_id: row.get(1)?,
            session_id: row.get(2)?,
            harness_version: row.get(3)?,
            host: row.get(4)?,
            requests: row.get(5)?,
            input: row.get(6)?,
            cache_read: row.get(7)?,
            cache_write: row.get(8)?,
            output: row.get(9)?,
            tool_calls: row.get(10)?,
            cost_usd: row.get(11)?,
            cost_source: row.get(12)?,
            pricing_version: row.get(13)?,
            lost_lines: row.get(14)?,
            log_fingerprint: row.get(15)?,
            imported_at: row.get(16)?,
        })
    })?;
    rows.collect()
}

/// The requests of one session, in the order they happened.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn requests(
    conn: &Connection,
    harness: &str,
    native_session_id: &str,
) -> rusqlite::Result<Vec<Request>> {
    let mut stmt = conn.prepare(
        "SELECT agent_id, request_id, model, at, input, cache_read, cache_write, output,
                tool_calls, context_window
         FROM context_requests WHERE harness = ?1 AND native_session_id = ?2
         ORDER BY at, request_id",
    )?;
    let rows = stmt.query_map([harness, native_session_id], |row| {
        Ok(Request {
            agent_id: row.get(0)?,
            request_id: row.get(1)?,
            model: row.get(2)?,
            at: row.get(3)?,
            input: row.get(4)?,
            cache_read: row.get(5)?,
            cache_write: row.get(6)?,
            cache_write_1h: None,
            output: row.get(7)?,
            tool_calls: row.get(8)?,
            context_window: row.get(9)?,
        })
    })?;
    rows.collect()
}

/// `(agent_id, at)` of every request of one native session that names an agent.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn agent_request_dates(
    conn: &Connection,
    native_session_id: &str,
) -> rusqlite::Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare(
        "SELECT agent_id, at FROM context_requests
         WHERE native_session_id = ?1 AND agent_id <> '' AND at <> '' ORDER BY at",
    )?;
    let rows = stmt.query_map([native_session_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    rows.collect()
}

/// What the main agent of one session loaded, as one range; `None` when no
/// load was recorded.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn loaded(
    conn: &Connection,
    harness: &str,
    native_session_id: &str,
) -> rusqlite::Result<Option<TokenRange>> {
    conn.query_row(
        "SELECT SUM(tokens_min), SUM(tokens_max) FROM context_loads
         WHERE harness = ?1 AND native_session_id = ?2 AND agent_id = ''",
        [harness, native_session_id],
        |row| {
            Ok(row
                .get::<_, Option<u64>>(0)?
                .zip(row.get::<_, Option<u64>>(1)?)
                .map(|(min, max)| TokenRange { min, max }))
        },
    )
}

/// The context window the harness reported on its most recent request that
/// reported one.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn latest_context_window(conn: &Connection) -> rusqlite::Result<Option<u64>> {
    conn.query_row(
        "SELECT context_window FROM context_requests WHERE context_window IS NOT NULL
         ORDER BY at DESC LIMIT 1",
        [],
        |row| row.get(0),
    )
    .optional()
}

fn delete_where(conn: &Connection, condition: &str, args: &[&str]) -> rusqlite::Result<usize> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let count = delete_rows_where(&tx, condition, args)?;
    tx.commit()?;
    Ok(count)
}

fn delete_rows_where(
    tx: &Transaction<'_>,
    condition: &str,
    args: &[&str],
) -> rusqlite::Result<usize> {
    for table in ["context_requests", "context_loads"] {
        tx.execute(
            &format!(
                "DELETE FROM {table} WHERE (harness, native_session_id) IN
                 (SELECT harness, native_session_id FROM context_session_totals WHERE {condition})"
            ),
            rusqlite::params_from_iter(args),
        )?;
    }
    tx.execute(
        &format!("DELETE FROM context_session_totals WHERE {condition}"),
        rusqlite::params_from_iter(args),
    )
}

const SESSION_KEY: &str = "harness = ?1 AND native_session_id = ?2";

fn delete_session_rows(
    conn: &Transaction<'_>,
    harness: &str,
    native_session_id: &str,
) -> rusqlite::Result<usize> {
    delete_rows_where(conn, SESSION_KEY, &[harness, native_session_id])
}

/// Delete one imported session and its requests and loads.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn delete_session(
    conn: &Connection,
    harness: &str,
    native_session_id: &str,
) -> rusqlite::Result<usize> {
    delete_where(conn, SESSION_KEY, &[harness, native_session_id])
}

/// Delete standalone rows for descendants of an unchanged session.
pub(crate) fn delete_sessions(
    conn: &mut Connection,
    harness: &str,
    native_session_ids: &[String],
) -> rusqlite::Result<()> {
    if native_session_ids.is_empty() {
        return Ok(());
    }
    let tx = Transaction::new(conn, TransactionBehavior::Immediate)?;
    for id in native_session_ids {
        delete_session_rows(&tx, harness, id)?;
    }
    tx.commit()
}

/// Delete the sessions imported before `cutoff`.
///
/// # Errors
/// When `SQLite` fails.
pub fn prune(conn: &Connection, cutoff: &str) -> rusqlite::Result<usize> {
    delete_where(conn, "imported_at < ?1", &[cutoff])
}

/// Delete every imported session.
///
/// # Errors
/// When `SQLite` fails.
pub fn forget(conn: &Connection) -> rusqlite::Result<usize> {
    delete_where(conn, "1", &[])
}
