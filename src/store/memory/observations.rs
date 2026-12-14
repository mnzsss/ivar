//! Writing and counting rows of the `observations` table.

use rusqlite::Connection;

use super::db::MemoryDb;
use super::fingerprints;
use super::retention::retained_sql;
use crate::domain::observation::Observation;
use crate::domain::sanitize::Sanitized;

/// Inserts `batch` in one transaction and returns how many rows were new; an
/// `event_id` already stored is ignored, which makes a replayed spool harmless.
///
/// # Errors
///
/// Returns the `SQLite` error; nothing from the batch is stored then.
pub fn insert_batch(
    db: &mut MemoryDb,
    batch: &[Sanitized<Observation>],
) -> rusqlite::Result<usize> {
    let tx = db.conn_mut().transaction()?;
    let mut inserted = 0;
    {
        let mut stmt = tx.prepare(
            "INSERT OR IGNORE INTO observations
               (event_id, source_event, occurred_at, session_id, native_session_id, provider,
                ivar_version, feature, parent_feature, repo, origin, importance, attempt_id, body)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
        )?;
        for item in batch {
            let o = item.as_observation();
            let new = stmt.execute(rusqlite::params![
                o.event_id,
                o.source_event,
                o.occurred_at,
                o.session_id,
                o.native_session_id,
                o.provider,
                o.ivar_version,
                o.feature,
                o.parent_feature,
                o.repo,
                o.origin,
                o.importance.get(),
                o.attempt_id,
                o.body
            ])?;
            // A replayed event is ignored above, so it never gets a second fingerprint.
            if new == 1 && fingerprints::is_fingerprinted(&o.source_event, &o.origin) {
                fingerprints::insert(
                    &tx,
                    tx.last_insert_rowid(),
                    &o.session_id,
                    &o.native_session_id,
                    &o.feature,
                    &o.occurred_at,
                    &o.body,
                )?;
            }
            inserted += new;
        }
    }
    tx.commit()?;
    Ok(inserted)
}

/// Row count per `source_event`, ordered by name.
///
/// # Errors
///
/// Returns the `SQLite` error when the query fails.
pub fn count_by_source_event(db: &MemoryDb) -> rusqlite::Result<Vec<(String, i64)>> {
    count_by_source_event_on(db.conn())
}

/// [`count_by_source_event`] on a bare connection, for a read that opened the
/// database read-only.
///
/// # Errors
///
/// Returns the `SQLite` error when the query fails.
pub fn count_by_source_event_on(conn: &Connection) -> rusqlite::Result<Vec<(String, i64)>> {
    let mut stmt = conn.prepare(
        "SELECT source_event, count(*) FROM observations GROUP BY source_event ORDER BY source_event",
    )?;
    stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

/// One stored observation as the read tools show it; `summary` is the first
/// line of `body`, cut to 160 characters.
#[derive(Debug, Clone)]
pub struct ObservationRow {
    pub id: i64,
    pub source_event: String,
    pub occurred_at: String,
    pub session_id: String,
    pub feature: String,
    pub summary: String,
    pub body: String,
}

/// Newest observations first, optionally limited to a `source_event` prefix
/// and one feature.
///
/// # Errors
///
/// Returns the `SQLite` error when the query fails.
pub fn recent_observations(
    db: &MemoryDb,
    limit: usize,
    source_prefix: Option<&str>,
    feature: Option<&str>,
) -> rusqlite::Result<Vec<ObservationRow>> {
    let mut stmt = db.conn().prepare(
        "SELECT id, source_event, occurred_at, session_id, feature, body FROM observations
         WHERE (?1 IS NULL OR substr(source_event, 1, length(?1)) = ?1)
           AND (?2 IS NULL OR feature = ?2)
         ORDER BY occurred_at DESC, id DESC LIMIT ?3",
    )?;
    stmt.query_map(
        rusqlite::params![
            source_prefix,
            feature,
            i64::try_from(limit).unwrap_or(i64::MAX)
        ],
        observation_row,
    )?
    .collect()
}

/// Observations of one session (matched on `session_id` or
/// `native_session_id`), oldest first, with `id` above `after_id`.
///
/// # Errors
///
/// Returns the `SQLite` error when the query fails.
pub fn session_observations(
    db: &MemoryDb,
    session: &str,
    limit: usize,
    after_id: Option<i64>,
) -> rusqlite::Result<Vec<ObservationRow>> {
    let mut stmt = db.conn().prepare(
        "SELECT id, source_event, occurred_at, session_id, feature, body FROM observations
         WHERE (session_id = ?1 OR native_session_id = ?1) AND id > ?2
         ORDER BY id ASC LIMIT ?3",
    )?;
    stmt.query_map(
        rusqlite::params![
            session,
            after_id.unwrap_or(0),
            i64::try_from(limit).unwrap_or(i64::MAX)
        ],
        observation_row,
    )?
    .collect()
}

/// Whether the session prompted or ran a tool, matched on `session_id` or
/// `native_session_id`.
///
/// # Errors
///
/// Returns the `SQLite` error when the query fails.
pub fn session_has_activity(conn: &Connection, session: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM observations
           WHERE (session_id = ?1 OR native_session_id = ?1)
             AND source_event IN ('session.prompted', 'session.tool'))",
        [session],
        |row| row.get(0),
    )
}

/// The bodies of the `session.tool` observations of one session (matched on
/// `session_id`), oldest first. Read-only.
///
/// # Errors
///
/// Returns the `SQLite` error when the query fails.
pub fn session_tool_bodies(conn: &Connection, session: &str) -> rusqlite::Result<Vec<String>> {
    conn.prepare_cached(
        "SELECT body FROM observations
          WHERE session_id = ?1 AND source_event = 'session.tool' ORDER BY id",
    )?
    .query_map([session], |row| row.get(0))?
    .collect()
}

/// Counts distinct sessions with retained tool observations and returns the
/// timestamp of the oldest such observation. Uses the native session id when
/// available and the ivar session id otherwise.
///
/// # Errors
///
/// Returns the SQLite error when the query fails.
pub fn tool_sessions(
    conn: &Connection,
    retention_cutoff: &str,
) -> rusqlite::Result<(u64, Option<String>)> {
    let retained = retained_sql("?1");
    conn.query_row(
        &format!(
            "SELECT COUNT(DISTINCT COALESCE(NULLIF(o.native_session_id, ''), o.session_id)),
                    MIN(o.occurred_at)
               FROM observations o WHERE o.source_event = 'session.tool' AND {retained}"
        ),
        [retention_cutoff],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
}

/// Checks whether one retained tool observation contains every needle.
/// Literal substring matching also works with truncated bodies.
///
/// # Errors
///
/// Returns the SQLite error when the query fails.
pub fn any_tool_body_contains(
    conn: &Connection,
    all_of: &[&str],
    retention_cutoff: &str,
) -> rusqlite::Result<bool> {
    use std::fmt::Write as _;

    let mut sql = format!(
        "SELECT EXISTS (SELECT 1 FROM observations o
           WHERE o.source_event = 'session.tool' AND {}",
        retained_sql("?1")
    );
    for n in 2..=all_of.len() + 1 {
        let _ = write!(sql, " AND instr(o.body, ?{n}) > 0");
    }
    sql.push(')');
    let params = std::iter::once(retention_cutoff).chain(all_of.iter().copied());
    conn.query_row(&sql, rusqlite::params_from_iter(params), |row| row.get(0))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeatureObservation {
    pub id: i64,
    pub source_event: String,
    pub occurred_at: String,
    pub session_id: String,
    pub feature: String,
    pub importance: u8,
    pub body: String,
}

/// The features asked for (`?1`, a JSON array) and the sessions that touched
/// one of them: the selection both feature reads share.
const WANTED_FEATURES_CTE: &str = "WITH wanted(name) AS (SELECT value FROM json_each(?1)),
      sessions(id) AS (
        SELECT DISTINCT session_id FROM observations
         WHERE session_id <> '' AND feature IN (SELECT name FROM wanted))";

/// The rows of a feature, or of a session that touched one: the `WHERE` both
/// feature reads share, after [`WANTED_FEATURES_CTE`].
const WANTED_ROWS: &str =
    "(feature IN (SELECT name FROM wanted) OR session_id IN (SELECT id FROM sessions))";

/// The provider session ids of the rows [`feature_observations_on`] selects:
/// the other way into a feature for a prompt that carries no `ivar` session.
///
/// # Errors
///
/// Returns the `SQLite` error when the query fails.
pub fn feature_native_sessions_on(
    conn: &Connection,
    features: &[String],
) -> rusqlite::Result<Vec<String>> {
    if features.is_empty() {
        return Ok(Vec::new());
    }
    let list = serde_json::to_string(features).unwrap_or_else(|_| "[]".to_owned());
    conn.prepare(&format!(
        "{WANTED_FEATURES_CTE}
         SELECT DISTINCT native_session_id FROM observations
          WHERE native_session_id <> '' AND {WANTED_ROWS}"
    ))?
    .query_map([list], |row| row.get(0))?
    .collect()
}

/// The rows of `features`, plus every row of a session that touched one of
/// them: a discovery session keeps its id when it converts to the feature.
///
/// # Errors
///
/// Returns the `SQLite` error when the query fails.
pub fn feature_observations(
    db: &MemoryDb,
    features: &[String],
) -> rusqlite::Result<Vec<FeatureObservation>> {
    feature_observations_on(db.conn(), features)
}

/// [`feature_observations`] on a bare connection, for a read that opened the
/// database read-only.
///
/// # Errors
///
/// Returns the `SQLite` error when the query fails.
pub fn feature_observations_on(
    conn: &Connection,
    features: &[String],
) -> rusqlite::Result<Vec<FeatureObservation>> {
    if features.is_empty() {
        return Ok(Vec::new());
    }
    let list = serde_json::to_string(features).unwrap_or_else(|_| "[]".to_owned());
    let mut stmt = conn.prepare(&format!(
        "{WANTED_FEATURES_CTE}
         SELECT id, source_event, occurred_at, session_id, feature, importance, body
           FROM observations
          WHERE {WANTED_ROWS}
          ORDER BY occurred_at, id"
    ))?;
    stmt.query_map([list], |row| {
        Ok(FeatureObservation {
            id: row.get(0)?,
            source_event: row.get(1)?,
            occurred_at: row.get(2)?,
            session_id: row.get(3)?,
            feature: row.get(4)?,
            importance: row.get(5)?,
            body: row.get(6)?,
        })
    })?
    .collect()
}

/// The `memory.page_written` rows that no session and no feature claimed,
/// recorded at or after `since` (an RFC 3339 UTC timestamp), oldest first:
/// what a memory server started outside any session wrote without `feature`.
///
/// # Errors
///
/// Returns the `SQLite` error when the query fails.
pub fn unattributed_page_writes(
    conn: &Connection,
    since: &str,
) -> rusqlite::Result<Vec<FeatureObservation>> {
    let mut stmt = conn.prepare(
        "SELECT id, source_event, occurred_at, session_id, feature, importance, body
           FROM observations
          WHERE source_event = 'memory.page_written'
            AND feature = '' AND session_id = '' AND occurred_at >= ?1
          ORDER BY occurred_at, id",
    )?;
    stmt.query_map([since], |row| {
        Ok(FeatureObservation {
            id: row.get(0)?,
            source_event: row.get(1)?,
            occurred_at: row.get(2)?,
            session_id: row.get(3)?,
            feature: row.get(4)?,
            importance: row.get(5)?,
            body: row.get(6)?,
        })
    })?
    .collect()
}

fn observation_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ObservationRow> {
    let body: String = row.get(5)?;
    Ok(ObservationRow {
        id: row.get(0)?,
        source_event: row.get(1)?,
        occurred_at: row.get(2)?,
        session_id: row.get(3)?,
        feature: row.get(4)?,
        summary: body
            .lines()
            .next()
            .unwrap_or("")
            .chars()
            .take(160)
            .collect(),
        body,
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/store/memory/observations.rs"]
mod tests;
