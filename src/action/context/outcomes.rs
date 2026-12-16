//! What happened around the context a session ran with: delivery events,
//! denied tool calls and user prompts, counted from `observations`. Only event
//! keys are read, never a body (ADR 0014 D2).

use std::collections::BTreeMap;
use std::io;

use rusqlite::{Connection, params};
use serde::Serialize;

/// Counts of the outcome signals of one session or feature.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Outcomes {
    /// Every `delivery.*` event by name, such as `delivery.refused`.
    pub delivery: BTreeMap<String, u64>,
    /// `guard.denied` events: tool calls the guard refused.
    pub guard_denied: u64,
    /// Every `session.prompted` event. All of them count: ivar does not tell a
    /// correction from any other prompt.
    pub prompts: u64,
}

impl Outcomes {
    /// The signals of the ivar session `session` (when not empty) and of the
    /// harness session `native`.
    ///
    /// # Errors
    ///
    /// When `SQLite` fails.
    pub fn of_session(conn: &Connection, session: &str, native: &str) -> rusqlite::Result<Self> {
        Self::count(
            conn,
            "(?1 <> '' AND session_id = ?1) OR (?2 <> '' AND native_session_id = ?2)",
            session,
            native,
        )
    }

    /// The signals recorded under `feature`.
    ///
    /// # Errors
    ///
    /// When `SQLite` fails.
    pub fn of_feature(conn: &Connection, feature: &str) -> rusqlite::Result<Self> {
        Self::count(conn, "feature = ?1 AND ?2 = ?2", feature, "")
    }

    fn count(conn: &Connection, scope: &str, a: &str, b: &str) -> rusqlite::Result<Self> {
        let mut stmt = conn.prepare(&format!(
            "SELECT source_event, COUNT(*) FROM observations
             WHERE ({scope})
               AND (source_event LIKE 'delivery.%' OR source_event IN ('guard.denied', 'session.prompted'))
             GROUP BY source_event"
        ))?;
        let rows = stmt.query_map(params![a, b], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, u64>(1)?))
        })?;
        let mut outcomes = Self::default();
        for row in rows {
            let (event, n) = row?;
            match event.as_str() {
                "guard.denied" => outcomes.guard_denied = n,
                "session.prompted" => outcomes.prompts = n,
                _ => {
                    outcomes.delivery.insert(event, n);
                }
            }
        }
        Ok(outcomes)
    }

    /// One line, such as `delivery.merged 1, guard.denied 2, prompts 4`.
    #[must_use]
    pub fn line(&self) -> String {
        let mut parts: Vec<String> = self
            .delivery
            .iter()
            .map(|(k, n)| format!("{k} {n}"))
            .collect();
        parts.push(format!("guard.denied {}", self.guard_denied));
        parts.push(format!("prompts {}", self.prompts));
        parts.join(", ")
    }

    pub(super) fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(w, "  outcomes: {}", self.line())
    }
}
