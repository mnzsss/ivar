//! What happened around the context a session ran with: delivery events,
//! denied tool calls and user prompts, counted from `observations`. Only event
//! keys are read, never a body (ADR 0014 D2).

use std::collections::BTreeMap;
use std::io;

use rusqlite::{Connection, ToSql};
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
    /// A row counts once, however many of the two ids it matches. The union is
    /// intended: an ivar session that ran several harness sessions (a resume)
    /// reports the signals of all of them, so the figure can exceed what the
    /// one harness session `native` did. A harness session has no such
    /// overlap when it is asked for with an empty `session`.
    ///
    /// # Errors
    ///
    /// When `SQLite` fails.
    pub fn of_session(conn: &Connection, session: &str, native: &str) -> rusqlite::Result<Self> {
        Self::count(
            conn,
            "(:session <> '' AND session_id = :session)
             OR (:native <> '' AND native_session_id = :native)",
            &[(":session", &session), (":native", &native)],
        )
    }

    /// The signals recorded under `feature`.
    ///
    /// # Errors
    ///
    /// When `SQLite` fails.
    pub fn of_feature(conn: &Connection, feature: &str) -> rusqlite::Result<Self> {
        Self::count(conn, "feature = :feature", &[(":feature", &feature)])
    }

    fn count(
        conn: &Connection,
        scope: &str,
        named: &[(&str, &dyn ToSql)],
    ) -> rusqlite::Result<Self> {
        let mut stmt = conn.prepare(&format!(
            "SELECT source_event, COUNT(*) FROM observations
             WHERE ({scope})
               AND (source_event LIKE 'delivery.%' OR source_event IN ('guard.denied', 'session.prompted'))
             GROUP BY source_event"
        ))?;
        let rows = stmt.query_map(named, |row| {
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
