//! Writing and reading rows of the `observations` table.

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

/// Visits each retained tool observation with its session key, timestamp,
/// importance and body. `since` keeps only observations at or after that
/// `occurred_at`; both are RFC 3339 UTC timestamps in the same format, so the
/// text comparison orders them chronologically.
///
/// # Errors
///
/// Returns the SQLite error when the query fails.
pub fn visit_retained_tools(
    conn: &Connection,
    retention_cutoff: &str,
    since: Option<&str>,
    mut visit: impl FnMut(&str, &str, u8, &str),
) -> rusqlite::Result<()> {
    let retained = retained_sql("?1");
    let since_clause = if since.is_some() {
        "AND o.occurred_at >= ?2"
    } else {
        ""
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT COALESCE(NULLIF(o.native_session_id, ''), o.session_id), o.occurred_at, o.importance, o.body
           FROM observations o
          WHERE o.source_event = 'session.tool' {since_clause} AND {retained}"
    ))?;
    let mut rows = match since {
        Some(since) => stmt.query([retention_cutoff, since])?,
        None => stmt.query([retention_cutoff])?,
    };
    while let Some(row) = rows.next()? {
        visit(
            &row.get::<_, String>(0)?,
            &row.get::<_, String>(1)?,
            row.get::<_, u8>(2)?,
            &row.get::<_, String>(3)?,
        );
    }
    Ok(())
}

/// Visit the repo and body of each retained tool observation without writing
/// to the store. The repo can be empty when the capture could not resolve it.
pub(crate) fn visit_retained_tool_repos(
    conn: &Connection,
    cutoff: &str,
    mut visit: impl FnMut(&str, u8, &str),
) -> rusqlite::Result<()> {
    let retained = retained_sql("?1");
    let mut stmt = conn.prepare(&format!(
        "SELECT o.repo, o.importance, o.body FROM observations o
          WHERE o.source_event = 'session.tool' AND {retained}"
    ))?;
    let mut rows = stmt.query([cutoff])?;
    while let Some(row) = rows.next()? {
        visit(
            &row.get::<_, String>(0)?,
            row.get(1)?,
            &row.get::<_, String>(2)?,
        );
    }
    Ok(())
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

/// Who an observation says it came from: identity columns only, never the body.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SessionIdentity {
    /// The `ivar` session; empty outside one.
    pub session_id: String,
    /// The harness's own session; empty when not recorded.
    pub native_session_id: String,
    /// The provider id the observation recorded.
    pub provider: String,
}

fn identities(conn: &Connection, sql: &str, arg: &str) -> rusqlite::Result<Vec<SessionIdentity>> {
    conn.prepare(sql)?
        .query_map([arg], |row| {
            Ok(SessionIdentity {
                session_id: row.get(0)?,
                native_session_id: row.get(1)?,
                provider: row.get(2)?,
            })
        })?
        .collect()
}

/// The distinct identities observed for the `ivar` sessions in `sessions`.
///
/// # Errors
///
/// Returns the `SQLite` error when the query fails.
pub fn session_identities(
    conn: &Connection,
    sessions: &[String],
) -> rusqlite::Result<Vec<SessionIdentity>> {
    if sessions.is_empty() {
        return Ok(Vec::new());
    }
    let list = serde_json::to_string(sessions).unwrap_or_else(|_| "[]".to_owned());
    identities(
        conn,
        "SELECT DISTINCT session_id, native_session_id, provider FROM observations
          WHERE session_id IN (SELECT value FROM json_each(?1))
          ORDER BY session_id, native_session_id, provider",
        &list,
    )
}

/// The distinct identities of the observations that name `feature` exactly.
///
/// # Errors
///
/// Returns the `SQLite` error when the query fails.
pub fn feature_identities(
    conn: &Connection,
    feature: &str,
) -> rusqlite::Result<Vec<SessionIdentity>> {
    identities(
        conn,
        "SELECT DISTINCT session_id, native_session_id, provider FROM observations
          WHERE feature = ?1
          ORDER BY session_id, native_session_id, provider",
        feature,
    )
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

const EVIDENCE_CONVERSATIONS: usize = 12;
const EVIDENCE_EVENTS: usize = 8;

#[derive(Debug, serde::Serialize)]
pub(crate) struct EvidenceEvent {
    pub event_id: String,
    pub occurred_at: String,
    pub source_event: String,
    pub feature: String,
    pub repo: String,
    pub body: String,
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct EvidenceSession {
    pub provider: String,
    pub native_session_id: String,
    pub session_id: String,
    pub events: Vec<EvidenceEvent>,
    pub truncated: bool,
}

pub(crate) enum EvidenceSelection {
    Ambiguous,
    Sessions(Vec<EvidenceSession>),
}

/// Select and resolve session aliases from one SQLite read snapshot.
/// The unique event_id constraint already deduplicates spool replays.
pub(crate) fn evidence_snapshot(
    conn: &Connection,
    session: Option<&str>,
    cutoff: &str,
    now: &str,
    idle_before: &str,
) -> rusqlite::Result<EvidenceSelection> {
    let mut stmt = conn.prepare(
        "WITH visible AS (
            SELECT id, provider, native_session_id, session_id, occurred_at, event_id,
                   source_event, origin, importance
              FROM observations
             WHERE source_event LIKE 'session.%'
               AND occurred_at BETWEEN :cutoff AND :now
         ), heads AS (
            SELECT provider, native_session_id FROM visible
             GROUP BY provider, native_session_id
            HAVING CASE WHEN :session IS NULL
                    THEN max(source_event = 'session.ended') OR max(occurred_at) < :idle_before
                    ELSE :session <> ''
                         AND max(native_session_id = :session OR session_id = :session)
                   END
         ), resolution AS (
            SELECT :session IS NOT NULL AND count(*) > 1 AS ambiguous FROM heads
         ), ranked AS (
            SELECT v.id, v.provider, v.native_session_id, v.occurred_at, v.event_id,
                   row_number() OVER (conversation ORDER BY v.occurred_at DESC, v.event_id DESC) AS rank,
                   count(*) OVER conversation AS event_count
              FROM visible v JOIN heads USING (provider, native_session_id)
             WHERE NOT (SELECT ambiguous FROM resolution)
               AND ((v.source_event = 'session.prompted' AND v.origin = 'user')
                 OR (v.source_event = 'session.tool' AND v.importance >= 6))
            WINDOW conversation AS (PARTITION BY v.provider, v.native_session_id)
         ), selected AS (
            SELECT provider, native_session_id, occurred_at, event_id
              FROM ranked WHERE rank = 1
             ORDER BY occurred_at DESC, event_id DESC, provider, native_session_id
             LIMIT :conversations
         )
         SELECT resolution.ambiguous, r.rank, o.provider, o.native_session_id, o.session_id,
                r.event_count > :events, o.event_id, o.occurred_at, o.source_event,
                o.feature, o.repo, o.body
           FROM resolution LEFT JOIN selected ON 1
           LEFT JOIN ranked r ON r.provider = selected.provider
                             AND r.native_session_id = selected.native_session_id
                             AND r.rank <= :events
           LEFT JOIN observations o ON o.id = r.id
          ORDER BY selected.occurred_at DESC, selected.event_id DESC,
                   selected.provider, selected.native_session_id, r.rank",
    )?;
    let mut rows = stmt.query(rusqlite::named_params! {
        ":session": session,
        ":cutoff": cutoff,
        ":now": now,
        ":idle_before": idle_before,
        ":conversations": EVIDENCE_CONVERSATIONS,
        ":events": EVIDENCE_EVENTS,
    })?;
    let mut sessions: Vec<EvidenceSession> = Vec::new();
    while let Some(row) = rows.next()? {
        if row.get::<_, bool>(0)? {
            return Ok(EvidenceSelection::Ambiguous);
        }
        let Some(rank) = row.get::<_, Option<i64>>(1)? else {
            break;
        };
        if rank == 1 {
            // The latest eligible event supplies the binding, even when empty.
            sessions.push(EvidenceSession {
                provider: row.get(2)?,
                native_session_id: row.get(3)?,
                session_id: row.get(4)?,
                truncated: row.get(5)?,
                events: Vec::new(),
            });
        }
        if let Some(head) = sessions.last_mut() {
            head.events.push(EvidenceEvent {
                event_id: row.get(6)?,
                occurred_at: row.get(7)?,
                source_event: row.get(8)?,
                feature: row.get(9)?,
                repo: row.get(10)?,
                body: row.get(11)?,
            });
        }
    }
    Ok(EvidenceSelection::Sessions(sessions))
}

#[cfg(test)]
#[path = "../../../tests/unit/store/memory/observations.rs"]
mod tests;
