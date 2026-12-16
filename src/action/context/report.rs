//! `ivar context report`: what a session's requests observed, how much of that
//! its inventory explains, and what it cost.

use std::io;

use serde::{Serialize, Serializer};

use crate::action::session::env::SessionEnv;
use crate::action::{Ctx, discover_hall, read_manifest};
use crate::domain::context::TokenRange;
use crate::domain::context::usage::Harness;
use crate::domain::name::SessionId;
use crate::domain::provider::Provider;
use crate::error::{Failure, Outcome, Report, WriteHuman};
use crate::providers;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::memory::db::MemoryDb;
use crate::store::memory::task_attempts;
use crate::store::memory::telemetry::{self, Totals};

use super::capabilities::{self, ContextCapabilities};
use super::consumption::{self, Consumption};
use super::first_request;
use super::gateway::{self, GatewayReport};
use super::outcomes::Outcomes;
use super::request_capture::{self, CapturedSession};
use super::usage::{ImportBatch, Imported, Roots};

pub mod feature;
pub mod list;

/// The schema name of `--json`.
pub const SCHEMA: &str = "ivar.context.report/2";

#[derive(Debug, Clone, Default)]
pub struct ReportInput {
    /// An `ivar` or harness session id. `None` reports the last one imported.
    pub session: Option<String>,
    /// Report every imported session on one line each, with a total.
    pub list: bool,
}

/// A count, or `unknown`. Never zero for something that was not observed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Count(pub Option<u64>);

impl Serialize for Count {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            Some(n) => s.serialize_u64(n),
            None => s.serialize_str("unknown"),
        }
    }
}

impl std::fmt::Display for Count {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Some(n) => write!(f, "{n}"),
            None => f.write_str("unknown"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Range {
    pub min: u64,
    pub max: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ContextReport {
    pub schema: &'static str,
    /// `off` when the hall disabled `context.telemetry`.
    pub telemetry: &'static str,
    pub sessions: Vec<Session>,
    /// Only with `--list`, which leaves `sessions` empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list: Option<list::SessionList>,
    /// The opt-in gateway source, apart from the sessions: absent unless the
    /// hall set `context.gateway`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gateway: Option<GatewayReport>,
    /// What request captures say about the sessions, apart from the harness
    /// logs: absent for a session with no captures.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub captured: Vec<CapturedSession>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Session {
    pub harness: String,
    pub capabilities: ContextCapabilities,
    pub session: String,
    pub native_session: String,
    pub harness_version: Option<String>,
    pub host: Option<String>,
    pub requests: u64,
    pub observed_input: u64,
    pub cached: Count,
    pub cache_written: Count,
    pub output: u64,
    pub tool_calls: Count,
    /// What the inventory explains of one request of the main agent; `None`
    /// when the session has no inventory.
    pub attributed: Option<Range>,
    /// What `attributed` was estimated from; `None` without it.
    pub attributed_basis: Option<&'static str>,
    pub cost_usd: Option<f64>,
    pub cost_source: String,
    pub pricing_version: String,
    pub latency: &'static str,
    pub lost_lines: u64,
    pub log: &'static str,
    pub coverage: &'static str,
    pub parser_version: &'static str,
    pub per_request: Vec<RequestRow>,
    /// The first request of the main agent by class (tool schemas, hook
    /// output, the harness system prompt as the remainder); absent when no
    /// capture or transcript measured a class.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_request: Option<first_request::FirstRequest>,
    /// Usage split by agent, task and retry.
    pub consumption: Consumption,
    /// Delivery events, denied tool calls and prompts of the session, to read
    /// beside what its context cost.
    pub outcomes: Outcomes,
}

#[derive(Debug, Clone, Serialize)]
pub struct RequestRow {
    pub request: String,
    pub agent: String,
    /// When the request was made; orders requests, never printed.
    #[serde(skip)]
    pub at: Option<String>,
    pub model: Option<String>,
    pub observed: u64,
    pub cached: Count,
    pub output: u64,
    pub tool_calls: Count,
    pub context_window: Count,
    /// `None`: nothing links this request to an inventory.
    pub attributed: Option<Range>,
    pub unattributed: Range,
}

fn request_rows(
    requests: Vec<crate::domain::context::usage::Request>,
    loaded: Option<TokenRange>,
) -> Vec<RequestRow> {
    requests
        .into_iter()
        .map(|r| {
            // A subagent has its own context: the session's inventory says
            // nothing about it.
            let attributed = loaded.filter(|_| r.agent_id.is_empty()).map(|t| Range {
                min: t.min.min(r.input),
                max: t.max.min(r.input),
            });
            let unattributed = attributed.map_or(
                Range {
                    min: r.input,
                    max: r.input,
                },
                |a| Range {
                    min: r.input - a.max,
                    max: r.input - a.min,
                },
            );
            RequestRow {
                request: r.request_id,
                agent: r.agent_id,
                at: r.at,
                model: r.model,
                observed: r.input,
                cached: Count(r.cache_read),
                output: r.output,
                tool_calls: Count(r.tool_calls),
                context_window: Count(r.context_window),
                attributed,
                unattributed,
            }
        })
        .collect()
}

/// The harness sessions a reference names, from what capture recorded.
fn captured(conn: &rusqlite::Connection, reference: Option<&str>) -> Vec<(String, String, String)> {
    let query = "SELECT session_id, native_session_id, provider FROM observations
                 WHERE native_session_id <> ''
                   AND (?1 IS NULL OR session_id = ?1 OR native_session_id = ?1)
                 ORDER BY id DESC LIMIT 1";
    let all = "SELECT DISTINCT session_id, native_session_id, provider FROM observations
               WHERE native_session_id <> '' AND (session_id = ?1 OR native_session_id = ?1)";
    let sql = if reference.is_some() { all } else { query };
    let Ok(mut stmt) = conn.prepare(sql) else {
        return Vec::new();
    };
    stmt.query_map([reference], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    })
    .map(|rows| rows.flatten().collect())
    .unwrap_or_default()
}

/// Import what is new in the session's logs, then report it.
pub fn run(ctx: &Ctx, input: &ReportInput) -> Outcome<ContextReport> {
    run_with(ctx, input, &Roots::from_env())
}

pub(super) fn run_with(ctx: &Ctx, input: &ReportInput, roots: &Roots) -> Outcome<ContextReport> {
    let layout = discover_hall(ctx)?;
    let reference = input.session.as_deref();
    let provider = match reference {
        Some(id) => SessionEnv::from_ambient(&layout, id).map(|env| env.provider),
        None => capabilities::current_provider(ctx),
    };
    if let Some(provider) = provider {
        capabilities::require_support(provider)?;
    }
    let manifest = read_manifest(&layout)?;
    let enabled = manifest.context_telemetry();
    let gateway_on = enabled && manifest.context_gateway().is_some();
    let failed =
        |e: &dyn std::fmt::Display| Failure::failed("context.telemetry_failed", e.to_string());
    let mut db = MemoryDb::open(layout.memory_db().as_std_path()).map_err(|e| failed(&e))?;
    let mut missing = false;
    let mut targets = captured(db.conn(), reference);
    let unsupported = targets
        .iter()
        .filter_map(|(_, _, provider)| provider.parse().ok())
        .find(|provider| !capabilities::supports_context(*provider));
    if let (Some(_), Some(provider)) = (reference, unsupported) {
        capabilities::require_support(provider)?;
    }
    if enabled {
        if targets.is_empty()
            && let Some(id) = reference
        {
            targets.push((String::new(), id.to_owned(), String::new()));
        }
        let mut batch = ImportBatch::new(roots);
        for (session, native, provider) in &targets {
            if provider
                .parse()
                .ok()
                .is_some_and(|p| !capabilities::supports_context(p))
            {
                continue;
            }
            let done = batch
                .import(db.conn_mut(), session, native)
                .map_err(|e| failed(&e))?;
            missing |= done == Imported::Missing;
        }
    }
    if input.list {
        let list = list::read(db.conn()).map_err(|e| failed(&e))?;
        return Ok(Report::new(ContextReport {
            schema: SCHEMA,
            telemetry: if enabled { "on" } else { "off" },
            sessions: Vec::new(),
            list: Some(list),
            gateway: None,
            captured: Vec::new(),
        }));
    }
    let gateway = if gateway_on {
        let path = gateway::configured_path(&manifest, roots);
        let status = gateway::import(db.conn_mut(), path.as_deref()).map_err(|e| failed(&e))?;
        Some(gateway::report(db.conn(), &status).map_err(|e| failed(&e))?)
    } else {
        None
    };
    let found = telemetry::totals(db.conn(), reference).map_err(|e| failed(&e))?;
    let captured = captured_sections(&layout, &manifest, db.conn(), &found, &targets, reference);
    if found.is_empty() && gateway.is_none() && captured.is_empty() {
        if let Some(provider) = unsupported {
            capabilities::require_support(provider)?;
        }
        let why = if !enabled {
            "the hall disabled `context.telemetry`"
        } else if missing {
            "no harness log was found for it"
        } else {
            "nothing was imported yet"
        };
        return Err(Failure::blocked(
            "context.no_telemetry",
            format!("there is no usage to report: {why}"),
        ));
    }
    let mut sessions = sessions_of(db.conn(), found, missing).map_err(|e| failed(&e))?;
    for s in &mut sessions {
        s.first_request = first_request::of(s, &captured, roots);
    }
    Ok(Report::new(ContextReport {
        schema: SCHEMA,
        telemetry: if enabled { "on" } else { "off" },
        sessions,
        list: None,
        gateway,
        captured,
    }))
}

/// Each stored total as a report section.
fn sessions_of(
    conn: &rusqlite::Connection,
    found: Vec<Totals>,
    missing: bool,
) -> rusqlite::Result<Vec<Session>> {
    found
        .into_iter()
        .map(|t| {
            let hosted = conn.query_row(
                "SELECT EXISTS (
                     SELECT 1 FROM observations
                     WHERE session_id = ?1 AND native_session_id = ?2
                       AND native_session_id <> '' AND provider = ?3
                 )",
                [
                    t.session_id.as_str(),
                    t.native_session_id.as_str(),
                    Provider::T3.id(),
                ],
                |row| row.get(0),
            )?;
            session(conn, t, missing, hosted)
        })
        .collect()
}

/// The captured section of every ivar session this report names.
fn captured_sections(
    layout: &Layout,
    manifest: &Manifest,
    conn: &rusqlite::Connection,
    found: &[Totals],
    targets: &[(String, String, String)],
    reference: Option<&str>,
) -> Vec<CapturedSession> {
    let mut ids: Vec<String> = found
        .iter()
        .map(|t| t.session_id.clone())
        .chain(targets.iter().map(|(session, _, _)| session.clone()))
        .chain(reference.map(str::to_owned))
        .filter(|id| !id.is_empty())
        .collect();
    ids.sort();
    ids.dedup();
    let mut sections: Vec<CapturedSession> = ids
        .iter()
        .filter_map(|id| SessionId::new(id).ok())
        .filter_map(|id| request_capture::section(layout, manifest, conn, &id))
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    let mut index = None;
    for total in found.iter().filter(|t| t.session_id.is_empty()) {
        let request_ids: std::collections::BTreeSet<String> =
            telemetry::requests(conn, &total.harness, &total.native_session_id)
                .unwrap_or_default()
                .into_iter()
                .map(|r| r.request_id)
                .collect();
        if !seen.insert(request_ids.clone()) {
            continue;
        }
        let index = index.get_or_insert_with(|| request_capture::RequestIndex::build(layout));
        sections.extend(request_capture::section_for_requests(
            index,
            &total.native_session_id,
            &request_ids,
        ));
    }
    sections
}

fn session(
    conn: &rusqlite::Connection,
    t: Totals,
    missing: bool,
    hosted: bool,
) -> rusqlite::Result<Session> {
    let loaded = telemetry::loaded(conn, &t.harness, &t.native_session_id)?;
    let requests = telemetry::requests(conn, &t.harness, &t.native_session_id)?;
    let harness = if t.harness == Harness::Codex.as_str() {
        Harness::Codex
    } else {
        Harness::ClaudeCode
    };
    let declared = providers::usage::declaration(harness);
    let consumption = consumption::compute(harness, &requests, &task_attempts::all(conn)?);
    let provider = if hosted || t.host.as_deref() == Some("T3 Code") {
        Provider::T3
    } else {
        match harness {
            Harness::ClaudeCode => Provider::ClaudeCode,
            Harness::Codex => Provider::Codex,
        }
    };
    let outcomes = Outcomes::of_session(conn, &t.session_id, &t.native_session_id)?;
    Ok(Session {
        capabilities: ContextCapabilities::new(provider, Some(harness)),
        harness: t.harness,
        session: t.session_id,
        native_session: t.native_session_id,
        harness_version: t.harness_version,
        host: t.host,
        requests: t.requests,
        observed_input: t.input,
        cached: Count(t.cache_read),
        cache_written: Count(t.cache_write),
        output: t.output,
        tool_calls: Count(t.tool_calls),
        attributed: loaded.map(|r| Range {
            min: r.min,
            max: r.max,
        }),
        attributed_basis: loaded.map(|_| "start_snapshot"),
        cost_usd: t.cost_usd,
        cost_source: t.cost_source,
        pricing_version: t.pricing_version,
        latency: "deferred",
        lost_lines: t.lost_lines,
        log: if missing { "missing" } else { "read" },
        coverage: declared.coverage,
        parser_version: declared.harness_version,
        per_request: request_rows(requests, loaded),
        first_request: None,
        consumption,
        outcomes,
    })
}

impl WriteHuman for ContextReport {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        if self.telemetry == "off" {
            writeln!(w, "Telemetry is off: showing what was imported before.")?;
        }
        if let Some(list) = &self.list {
            return list.write_human(w);
        }
        for s in &self.sessions {
            writeln!(
                w,
                "{} session {} ({}{})",
                s.harness,
                s.native_session,
                s.harness_version.as_deref().unwrap_or("version unknown"),
                s.host
                    .as_deref()
                    .map(|h| format!(", hosted by {h}"))
                    .unwrap_or_default()
            )?;
            writeln!(
                w,
                "  {} requests: {} input observed ({} cached), {} output, {} tool calls",
                s.requests, s.observed_input, s.cached, s.output, s.tool_calls
            )?;
            s.capabilities.write_human(w)?;
            let first = s.per_request.iter().find(|r| r.agent.is_empty());
            if let Some(r) = first {
                writeln!(
                    w,
                    "  First request model: {}",
                    r.model.as_deref().unwrap_or("unknown")
                )?;
                match r.attributed {
                    Some(a) => writeln!(
                        w,
                        "  first request: {} observed, {}-{} attributed (estimated from the session's start snapshot), {}-{} unattributed",
                        r.observed, a.min, a.max, r.unattributed.min, r.unattributed.max
                    )?,
                    None => writeln!(
                        w,
                        "  first request: {} observed, none attributed (no start snapshot: the session did not start through `ivar`)",
                        r.observed
                    )?,
                }
            }
            if let Some(split) = &s.first_request {
                first_request::write_human(split, w)?;
            }
            match s.cost_usd {
                Some(cost) => writeln!(w, "  cost: ${cost:.4} ({})", s.cost_source)?,
                None => writeln!(w, "  cost: unknown")?,
            }
            writeln!(w, "  latency: {}", s.latency)?;
            if s.lost_lines > 0 {
                writeln!(w, "  {} log lines could not be read", s.lost_lines)?;
            }
            if s.log == "missing" {
                writeln!(w, "  a log of this session is missing")?;
            }
            writeln!(w, "  coverage: {}", s.coverage)?;
            s.consumption.write_human(w)?;
            s.outcomes.write_human(w)?;
        }
        if let Some(gateway) = &self.gateway {
            gateway.write_human(w)?;
        }
        for captured in &self.captured {
            captured.write_human(w)?;
        }
        Ok(())
    }
}
