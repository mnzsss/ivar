//! `ivar context report --feature`: tokens and cost across every session a
//! Feature used, each native session counted once.

use std::collections::{BTreeMap, BTreeSet};
use std::io;

use serde::Serialize;

use crate::action::{Ctx, discover_hall, read_manifest};
use crate::domain::name::FeatureName;
use crate::domain::provider::Provider;
use crate::error::{Failure, Outcome, Report, WriteHuman};
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::memory::db::MemoryDb;
use crate::store::memory::observations::{self, SessionIdentity};
use crate::store::memory::{task_attempts, telemetry};

use super::super::outcomes::Outcomes;
use super::super::usage::{ImportBatch, Imported, Roots};

mod link;
mod sums;
pub mod time;

use sums::{Acc, Level, Usage};
use time::{FeatureTime, Retry};

/// The schema name of `--json`.
pub const SCHEMA: &str = "ivar.context.feature/1";

#[derive(Debug, Clone, Serialize)]
pub struct FeatureUsageReport {
    pub schema: &'static str,
    pub feature: String,
    /// `on`, or `disabled` when the hall turned `context.telemetry` off:
    /// nothing was imported or read.
    pub telemetry: &'static str,
    pub coverage: Coverage,
    pub sessions: Vec<FeatureSession>,
    /// The sum of `sessions`.
    pub total: Usage,
    /// Observed, waiting and rework time, with the rule that measured them.
    pub time: FeatureTime,
    /// Why `time` is not complete: `no_run`, `run_open`, `run_dates_invalid`,
    /// `run_legacy_import`, `rework_unattributed`.
    pub time_gaps: Vec<&'static str>,
    /// Sessions that observations tie to this feature by name only. They are
    /// listed and never counted.
    pub unattributed: Vec<Unattributed>,
    /// Delivery events, denied tool calls and prompts recorded under the
    /// feature. Observations carry no agent id, so they are not split by
    /// attempt; retries per task are in `ivar context report`.
    pub outcomes: Outcomes,
}

/// How much of the feature's native sessions could be counted.
#[derive(Debug, Clone, Serialize)]
pub struct Coverage {
    /// `complete`, `partial`, `none` or `disabled`.
    pub state: &'static str,
    pub sessions: usize,
    pub native_sessions: usize,
    pub counted: usize,
    pub uncounted: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct FeatureSession {
    pub session: String,
    /// Where the link was recorded: `coordinator`, `checkpoint`, `session`.
    pub linked_by: Vec<&'static str>,
    /// `counted`, `partial`, `unknown`, `empty`, `shared` (its native
    /// sessions were counted under an earlier session) or `disabled`.
    pub state: &'static str,
    pub native_sessions: Vec<NativeLine>,
    pub usage: Usage,
}

#[derive(Debug, Clone, Serialize)]
pub struct NativeLine {
    pub native_session: String,
    pub provider: String,
    /// `counted`, `no_log`, `subagent`, `unsupported` or `unknown_origin`.
    pub state: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct Unattributed {
    pub session: String,
    pub native_session: String,
    pub provider: String,
}

/// Report one feature's usage, importing only the logs it is linked to.
pub fn run(ctx: &Ctx, feature: &str) -> Outcome<FeatureUsageReport> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;
    let feature = FeatureName::new(feature)?;
    feature_report(&layout, &manifest, &feature).map(Report::new)
}

/// # Errors
///
/// When the feature does not exist, a record cannot be read or telemetry
/// fails.
pub(crate) fn feature_report(
    layout: &Layout,
    manifest: &Manifest,
    feature: &FeatureName,
) -> Result<FeatureUsageReport, Failure> {
    feature_report_with(layout, manifest, feature, &Roots::from_env())
}

pub(super) fn feature_report_with(
    layout: &Layout,
    manifest: &Manifest,
    feature: &FeatureName,
    roots: &Roots,
) -> Result<FeatureUsageReport, Failure> {
    crate::action::feature::relations::read_feature(layout, feature)?;
    let links = link::linked(layout, feature)?;
    let failed =
        |e: &dyn std::fmt::Display| Failure::failed("context.telemetry_failed", e.to_string());
    if !manifest.context_telemetry() {
        let measured = time::measure(&link::runs(layout, feature)?, None);
        return Ok(disabled(feature, links, measured));
    }
    let mut db = MemoryDb::open(layout.memory_db().as_std_path()).map_err(|e| failed(&e))?;
    let ids: Vec<String> = links.keys().cloned().collect();
    let identities = observations::session_identities(db.conn(), &ids).map_err(|e| failed(&e))?;
    let imported = import_linked(&mut db, roots, &identities).map_err(|e| failed(&e))?;
    // A native session belongs to the first ivar session that names it, in
    // session-id order (not start time), so a provider switch inside one session, or a resume from another, counts once.
    let mut claimed: BTreeSet<String> = BTreeSet::new();
    let mut sessions = Vec::new();
    let mut total = Acc::default();
    for (session, via) in links {
        let natives = natives_of(&identities, &session);
        let shared = !natives.is_empty();
        let mut acc = Acc::default();
        let mut lines = Vec::new();
        let mut empty_logs = 0;
        for (native, provider) in natives {
            if !claimed.insert(native.clone()) {
                continue;
            }
            let line = import_one(
                db.conn(),
                imported.get(&native).copied(),
                &native,
                &provider,
                &mut acc,
            )
            .map_err(|e| failed(&e))?;
            empty_logs += usize::from(line.1);
            lines.push(line.0);
        }
        // No native session at all: proven empty only when it recorded no
        // prompt and no tool call; any use without a log is unknown.
        let proven_empty = !shared
            && !observations::session_has_activity(db.conn(), &session).map_err(|e| failed(&e))?;
        if !shared && !proven_empty {
            acc.uncounted();
        }
        let usage = acc.usage();
        let state = state_of(&usage, shared, proven_empty, &lines, empty_logs);
        total.merge(&acc);
        sessions.push(FeatureSession {
            session,
            linked_by: via.into_iter().collect(),
            state,
            native_sessions: lines,
            usage,
        });
    }
    let unattributed = observations::feature_identities(db.conn(), feature.as_str())
        .map_err(|e| failed(&e))?
        .into_iter()
        .filter(|id| !sessions.iter().any(|s| s.session == id.session_id))
        .map(
            |SessionIdentity {
                 session_id,
                 native_session_id,
                 provider,
             }| Unattributed {
                session: session_id,
                native_session: native_session_id,
                provider,
            },
        )
        .collect();
    let retries = retries_of(db.conn(), feature, &claimed).map_err(|e| failed(&e))?;
    let measured = time::measure(&link::runs(layout, feature)?, Some(&retries));
    let (counted, native_total) = total.units();
    let state = if counted == native_total {
        "complete"
    } else if counted == 0 {
        "none"
    } else {
        "partial"
    };
    Ok(FeatureUsageReport {
        schema: SCHEMA,
        feature: feature.as_str().to_owned(),
        telemetry: "on",
        coverage: Coverage {
            state,
            sessions: sessions.len(),
            native_sessions: native_total,
            counted,
            uncounted: native_total - counted,
        },
        sessions,
        total: total.usage(),
        time: measured.time,
        time_gaps: measured.gaps,
        unattributed,
        outcomes: Outcomes::of_feature(db.conn(), feature.as_str()).map_err(|e| failed(&e))?,
    })
}

/// The retried attempts of this feature's tasks, each with the request dates
/// of its agent when exactly one counted native session holds that agent.
fn retries_of(
    conn: &rusqlite::Connection,
    feature: &FeatureName,
    natives: &BTreeSet<String>,
) -> rusqlite::Result<Vec<Retry>> {
    let prefix = format!("{}/", feature.as_str());
    let mut rows = Vec::new();
    for native in natives {
        for (agent, at) in telemetry::agent_request_dates(conn, native)? {
            rows.push((native.clone(), agent, at));
        }
    }
    let by_agent = time::dates_by_agent(&rows);
    Ok(task_attempts::for_feature(conn, feature.as_str())?
        .into_iter()
        .filter(|a| a.attempt > 1 && a.task.strip_prefix(&prefix).is_some_and(|t| !t.is_empty()))
        .map(|a| Retry {
            dates: by_agent
                .get(&a.agent_id)
                .filter(|(natives, _)| *natives == 1)
                .map(|(_, dates)| dates.clone()),
        })
        .collect())
}

/// What one session's usage amounts to.
fn state_of(
    usage: &Usage,
    shared: bool,
    proven_empty: bool,
    lines: &[NativeLine],
    empty_logs: usize,
) -> &'static str {
    let uncounted = usage.coverage.requests != Level::Complete;
    if shared && lines.is_empty() {
        "shared"
    } else if proven_empty || (empty_logs > 0 && !uncounted && lines.len() == empty_logs) {
        "empty"
    } else if !uncounted {
        "counted"
    } else if usage.coverage.requests != Level::None {
        "partial"
    } else {
        "unknown"
    }
}

type Links = BTreeMap<String, BTreeSet<&'static str>>;

/// What the report says when telemetry is off: the links, and no usage.
fn disabled(feature: &FeatureName, links: Links, measured: time::Measured) -> FeatureUsageReport {
    let mut total = Acc::default();
    let sessions = links
        .into_iter()
        .map(|(session, via)| {
            let mut acc = Acc::default();
            acc.uncounted();
            total.merge(&acc);
            FeatureSession {
                session,
                linked_by: via.into_iter().collect(),
                state: "disabled",
                native_sessions: Vec::new(),
                usage: acc.usage(),
            }
        })
        .collect::<Vec<_>>();
    // With no linked session the total is still unobserved, not zero.
    if sessions.is_empty() {
        total.uncounted();
    }
    FeatureUsageReport {
        schema: SCHEMA,
        feature: feature.as_str().to_owned(),
        telemetry: "disabled",
        coverage: Coverage {
            state: "disabled",
            sessions: sessions.len(),
            native_sessions: 0,
            counted: 0,
            uncounted: 0,
        },
        sessions,
        total: total.usage(),
        time: measured.time,
        time_gaps: measured.gaps,
        unattributed: Vec::new(),
        outcomes: Outcomes::default(),
    }
}

/// Import every linked log once, first: a Codex subagent is only known to be
/// counted once its parent has been imported.
fn import_linked(
    db: &mut MemoryDb,
    roots: &Roots,
    identities: &[SessionIdentity],
) -> rusqlite::Result<BTreeMap<String, Imported>> {
    let mut batch = ImportBatch::new(roots);
    let mut imported = BTreeMap::new();
    let sessions: BTreeSet<&str> = identities.iter().map(|id| id.session_id.as_str()).collect();
    for session in sessions {
        for (native, provider) in natives_of(identities, session) {
            if reads_logs(&provider) && !imported.contains_key(&native) {
                let done = batch.import(db.conn_mut(), session, &native)?;
                imported.insert(native, done);
            }
        }
    }
    Ok(imported)
}

/// The native sessions an `ivar` session was seen running, by id, with the
/// provider that recorded it.
fn natives_of(identities: &[SessionIdentity], session: &str) -> BTreeMap<String, String> {
    let mut natives = BTreeMap::new();
    for id in identities
        .iter()
        .filter(|id| id.session_id == session && !id.native_session_id.is_empty())
    {
        let slot: &mut String = natives.entry(id.native_session_id.clone()).or_default();
        // Keep a provider that has a harness log over one that has none.
        if slot.is_empty() || reads_logs(&id.provider) && !reads_logs(slot) {
            slot.clone_from(&id.provider);
        }
    }
    natives
}

/// Claude Code and Codex write the logs ivar imports; T3 sessions are read through the same logs.
fn reads_logs(provider: &str) -> bool {
    provider
        .parse::<Provider>()
        .is_ok_and(|p| matches!(p, Provider::ClaudeCode | Provider::Codex | Provider::T3))
}

/// Add what is stored for one native session to `acc`. The flag says its log
/// was read and held no request.
fn import_one(
    conn: &rusqlite::Connection,
    imported: Option<Imported>,
    native: &str,
    provider: &str,
    acc: &mut Acc,
) -> rusqlite::Result<(NativeLine, bool)> {
    let line = |state| NativeLine {
        native_session: native.to_owned(),
        provider: provider.to_owned(),
        state,
    };
    if provider.parse::<Provider>().is_err() {
        acc.uncounted();
        return Ok((line("unknown_origin"), false));
    }
    if !reads_logs(provider) {
        // OpenCode and OMP keep no log ivar can read.
        acc.uncounted();
        return Ok((line("unsupported"), false));
    }
    if imported == Some(Imported::Subagent) {
        // Its usage is inside its parent's. Only when that parent is not
        // stored is the usage lost, and then it is unknown.
        if !telemetry::subagent_counted(conn, native)? {
            acc.uncounted();
        }
        return Ok((line("subagent"), false));
    }
    let rows = telemetry::totals_for_native(conn, native)?;
    if rows.is_empty() {
        acc.uncounted();
        return Ok((line("no_log"), false));
    }
    acc.counted(&rows);
    let empty = rows.iter().all(|t| t.requests == 0);
    Ok((line("counted"), empty))
}

fn money(cost: Option<f64>) -> String {
    cost.map_or_else(|| "unknown".to_owned(), |cost| format!("${cost:.4}"))
}

fn usage_line(w: &mut impl io::Write, u: &Usage) -> io::Result<()> {
    writeln!(
        w,
        "{} requests: {} input, {} output, {} cache read, {} cache written, cost {} ({}, prices {})",
        u.requests,
        u.input,
        u.output,
        u.cache_read,
        u.cache_written,
        money(u.cost_usd),
        u.cost_source,
        u.pricing_version
    )
}

impl WriteHuman for FeatureUsageReport {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(w, "Usage of feature {}", self.feature)?;
        if self.telemetry == "disabled" {
            writeln!(w, "  telemetry is disabled: no log was imported or read")?;
        }
        for s in &self.sessions {
            write!(w, "  session {} ({}): ", s.session, s.state)?;
            usage_line(w, &s.usage)?;
            for n in &s.native_sessions {
                writeln!(
                    w,
                    "    {} native session {} ({})",
                    n.provider, n.native_session, n.state
                )?;
            }
        }
        write!(w, "  total: ")?;
        usage_line(w, &self.total)?;
        let t = &self.time;
        let s = |v: Option<u64>| v.map_or_else(|| "unknown".to_owned(), |v| format!("{v}s"));
        writeln!(
            w,
            "  time: observed {}, waiting {}, rework {}, unclassified {}, {} open run(s)",
            s(t.observed_seconds),
            s(t.waiting_seconds),
            s(t.rework_seconds),
            s(t.unclassified_seconds),
            t.open_intervals
        )?;
        if !self.time_gaps.is_empty() {
            writeln!(w, "  time gaps: {}", self.time_gaps.join(", "))?;
        }
        self.outcomes.write_human(w)?;
        let c = &self.coverage;
        writeln!(
            w,
            "  coverage: {} ({} of {} native sessions counted)",
            c.state, c.counted, c.native_sessions
        )?;
        for u in &self.unattributed {
            writeln!(
                w,
                "  unattributed: session {:?}, native session {:?} ({}) named the feature but is not linked",
                u.session, u.native_session, u.provider
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/context/report_feature.rs"]
mod tests;
