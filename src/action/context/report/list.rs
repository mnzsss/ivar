//! `ivar context report --list`: one line per imported session, and a total.

use std::io;

use rusqlite::Connection;
use serde::Serialize;

use super::Count;
use crate::error::WriteHuman;
use crate::store::memory::telemetry;

#[derive(Debug, Clone, Serialize)]
pub struct SessionList {
    pub sessions: Vec<SessionLine>,
    pub total: ListTotal,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionLine {
    pub harness: String,
    pub native_session: String,
    /// The `ivar` session; empty when the harness ran outside one.
    pub session: String,
    pub imported_at: String,
    pub requests: u64,
    pub observed_input: u64,
    pub cached: Count,
    pub output: u64,
    pub cost_usd: Option<f64>,
}

/// Missing values make a total unknown only for sessions with requests.
/// Reported costs count even for sessions with no requests.
#[derive(Debug, Clone, Serialize)]
pub struct ListTotal {
    pub requests: u64,
    pub observed_input: u64,
    pub cached: Count,
    pub output: u64,
    pub cost_usd: Option<f64>,
}

pub(super) fn read(conn: &Connection) -> rusqlite::Result<SessionList> {
    let sessions: Vec<SessionLine> = telemetry::all_totals(conn)?
        .into_iter()
        .map(|t| SessionLine {
            harness: t.harness,
            native_session: t.native_session_id,
            session: t.session_id,
            imported_at: t.imported_at,
            requests: t.requests,
            observed_input: t.input,
            cached: Count(t.cache_read),
            output: t.output,
            cost_usd: t.cost_usd,
        })
        .collect();
    let with_requests = || sessions.iter().filter(|s| s.requests > 0);
    let total = ListTotal {
        requests: with_requests().map(|s| s.requests).sum(),
        observed_input: with_requests().map(|s| s.observed_input).sum(),
        cached: Count(with_requests().map(|s| s.cached.0).sum()),
        output: with_requests().map(|s| s.output).sum(),
        // Not `sum`: an empty float sum is -0.0.
        cost_usd: sessions.iter().try_fold(0.0, |sum, s| {
            let cost = s.cost_usd.or_else(|| (s.requests == 0).then_some(0.0))?;
            Some(sum + cost)
        }),
    };
    Ok(SessionList { sessions, total })
}

fn money(cost: Option<f64>) -> String {
    cost.map_or_else(|| "unknown".to_owned(), |cost| format!("${cost:.4}"))
}

impl WriteHuman for SessionList {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        for s in &self.sessions {
            writeln!(
                w,
                "{} session {} (ivar {}), imported {}",
                s.harness,
                s.native_session,
                if s.session.is_empty() {
                    "-"
                } else {
                    &s.session
                },
                s.imported_at
            )?;
            writeln!(
                w,
                "  {} requests: {} input observed ({} cached), {} output, cost {}",
                s.requests,
                s.observed_input,
                s.cached,
                s.output,
                money(s.cost_usd)
            )?;
        }
        let t = &self.total;
        writeln!(
            w,
            "total of {} sessions: {} requests, {} input observed ({} cached), {} output, cost {}",
            self.sessions.len(),
            t.requests,
            t.observed_input,
            t.cached,
            t.output,
            money(t.cost_usd)
        )
    }
}
