//! `ivar context usage`: what the recorded tool calls say the loaded context
//! was used for. Read-only; names, counts and dates only, never a call's input.

use std::collections::{BTreeMap, BTreeSet};
use std::io;

use serde::Serialize;

use crate::action::context::inspect::{DoctorScan, doctor_home, scan_for_doctor};
use crate::action::context::tool_usage::UsageIndex;
use crate::action::{Ctx, discover_hall, read_manifest};
use crate::domain::context::{Part, counted_entries};
use crate::domain::observation::{Importance, ToolEffect};
use crate::error::{Failure, Outcome, Report, Warning, WriteHuman};
use crate::infra::clock::now_epoch_secs;
use crate::store::memory::db::{ReadOnlyOpen, open_current_read_only};
use crate::store::memory::observations;
use crate::store::memory::retention::{SESSION_RETENTION_DAYS, cutoff_before};

/// The schema name of `--json`.
pub const SCHEMA: &str = "ivar.context.usage/1";

#[derive(Debug, Clone, Default)]
pub struct UsageInput {
    /// Only calls from the last `since_days` days; `None` is the whole retained window.
    pub since_days: Option<u64>,
    pub detail: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct UsageReport {
    pub schema: &'static str,
    pub window: Window,
    /// Inventory skills, never-used first, then by start bytes per invocation.
    pub skills: Vec<SkillRow>,
    pub tools: Vec<ToolRow>,
    pub servers: Vec<ToolRow>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Window {
    /// The days `--since` asked for, after the retention limit; `null` is the whole window.
    pub since_days: Option<u64>,
    pub retention_days: u64,
    /// The `occurred_at` of the oldest call read; `null` when there is none.
    pub oldest: Option<String>,
    pub sessions: u64,
    pub calls: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SkillRow {
    pub id: String,
    pub name: String,
    pub invocations: u64,
    pub sessions: u64,
    pub last_used: Option<String>,
    /// Bytes loaded before the first prompt (every part except the body).
    pub startup_bytes: u64,
    /// `startup_bytes / invocations`; `null` with `never_used`.
    pub bytes_per_invocation: Option<f64>,
    pub never_used: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) evidence: Option<super::opportunities::OpportunitySummary>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolRow {
    pub name: String,
    pub calls: u64,
    pub sessions: u64,
    pub failures: u64,
}

#[derive(Default)]
struct Counter {
    calls: u64,
    failures: u64,
    sessions: BTreeSet<String>,
    last: String,
}

impl Counter {
    fn add(&mut self, session: &str, at: &str, failed: bool) {
        self.calls += 1;
        self.failures += u64::from(failed);
        if !self.sessions.contains(session) {
            self.sessions.insert(session.to_owned());
        }
        if at > self.last.as_str() {
            at.clone_into(&mut self.last);
        }
    }
}

fn rows(counters: BTreeMap<String, Counter>) -> Vec<ToolRow> {
    let mut rows: Vec<ToolRow> = counters
        .into_iter()
        .map(|(name, c)| ToolRow {
            name,
            calls: c.calls,
            sessions: c.sessions.len() as u64,
            failures: c.failures,
        })
        .collect();
    rows.sort_by(|a, b| b.calls.cmp(&a.calls).then_with(|| a.name.cmp(&b.name)));
    rows
}

fn skill_rows(
    scan: &DoctorScan,
    index: &UsageIndex<'_>,
    loaded: &BTreeMap<String, Counter>,
    detail: bool,
) -> Vec<SkillRow> {
    let names: BTreeMap<String, String> = scan
        .skill_locations
        .iter()
        .map(|(id, location)| {
            let name = location
                .qualified_name
                .clone()
                .or_else(|| {
                    location
                        .path
                        .parent()
                        .and_then(camino::Utf8Path::file_name)
                        .map(str::to_owned)
                })
                .unwrap_or_else(|| id.to_string());
            (id.to_string(), name)
        })
        .collect();
    let counted = counted_entries(&scan.entries);
    let mut skills: Vec<SkillRow> = index
        .candidates
        .iter()
        .filter_map(|(id, members)| {
            let name = names.get(id)?;
            let members: BTreeSet<&str> = members.iter().map(String::as_str).collect();
            let startup_bytes: u64 = counted
                .iter()
                .filter(|e| e.part != Part::Body && members.contains(e.source.id.as_str()))
                .map(|e| e.bytes)
                .sum();
            let used = loaded.get(id);
            let invocations = used.map_or(0, |c| c.calls);
            let ratio = (invocations > 0)
                .then(|| (startup_bytes as f64 / invocations as f64 * 10.0).round() / 10.0);
            Some(SkillRow {
                id: id.clone(),
                name: name.clone(),
                invocations,
                sessions: used.map_or(0, |c| c.sessions.len() as u64),
                last_used: used.map(|c| c.last.clone()),
                startup_bytes,
                bytes_per_invocation: ratio,
                never_used: invocations == 0,
                evidence: detail.then(|| super::opportunities::summarize(&super::opportunities::Evidence {
                    complete: false,
                    exposed: false,
                    eligible: 0,
                    selected: 0,
                    missing_reason: Some("retained records do not link a task packet to the historical catalog delivered to this session".to_owned()),
                })),
            })
        })
        .collect();
    skills.sort_by(|a, b| {
        b.never_used
            .cmp(&a.never_used)
            .then_with(|| {
                b.bytes_per_invocation
                    .partial_cmp(&a.bytes_per_invocation)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| b.startup_bytes.cmp(&a.startup_bytes))
            .then_with(|| a.name.cmp(&b.name))
    });
    skills
}

fn limit_since(since: Option<u64>, warnings: &mut Vec<Warning>) -> Option<u64> {
    since.map(|days| {
        if days > SESSION_RETENTION_DAYS {
            warnings.push(
                Warning::new(
                    "context.usage_since_limited",
                    "--since",
                    format!(
                        "ivar keeps tool calls for {SESSION_RETENTION_DAYS} days, so {days}d was limited to {SESSION_RETENTION_DAYS}d"
                    ),
                )
                .advisory(),
            );
        }
        days.min(SESSION_RETENTION_DAYS)
    })
}

fn empty_report(since_days: Option<u64>, warnings: Vec<Warning>) -> Report<UsageReport> {
    Report::with_warnings(
        UsageReport {
            schema: SCHEMA,
            window: Window {
                since_days,
                retention_days: SESSION_RETENTION_DAYS,
                oldest: None,
                sessions: 0,
                calls: 0,
            },
            skills: Vec::new(),
            tools: Vec::new(),
            servers: Vec::new(),
        },
        warnings,
    )
}

/// Read the retained tool calls and attribute them. Read-only.
pub fn run(ctx: &Ctx, input: &UsageInput) -> Outcome<UsageReport> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;
    let mut warnings = Vec::new();
    let since_days = limit_since(input.since_days, &mut warnings);
    let path = layout.memory_db();
    if !path.exists() {
        warnings.push(
            Warning::new(
                "context.usage_no_memory",
                "memory.db",
                "there is no memory.db yet, so no tool calls were recorded",
            )
            .advisory(),
        );
        return Ok(empty_report(since_days, warnings));
    }
    let failed = |e: &dyn std::fmt::Display| Failure::failed("context.usage_failed", e.to_string());
    let conn = match open_current_read_only(path.as_std_path()).map_err(|e| failed(&e))? {
        ReadOnlyOpen::Current(conn) => conn,
        ReadOnlyOpen::Outdated { found, current } => {
            return Err(super::snapshot::outdated_store(found, current));
        }
    };
    let scan = scan_for_doctor(ctx, &layout, doctor_home())?;
    let sources: Vec<_> = {
        let mut seen = BTreeSet::new();
        scan.entries
            .iter()
            .map(|e| &e.source)
            .filter(|s| seen.insert(s.id.clone()))
            .collect()
    };
    let index = UsageIndex::new(&scan, &sources, manifest.name(), manifest.mcp_servers());

    let now = now_epoch_secs().max(0).unsigned_abs();
    let retention_cutoff = cutoff_before(now, SESSION_RETENTION_DAYS);
    let since = since_days.map(|days| cutoff_before(now, days));
    let failure_importance = Importance::session_tool(ToolEffect::Failed).get();

    let mut tools: BTreeMap<String, Counter> = BTreeMap::new();
    let mut servers: BTreeMap<String, Counter> = BTreeMap::new();
    let mut loaded: BTreeMap<String, Counter> = BTreeMap::new();
    let mut sessions = BTreeSet::new();
    let mut oldest = String::new();
    let mut calls = 0_u64;
    observations::visit_retained_tools(
        &conn,
        &retention_cutoff,
        since.as_deref(),
        |session, at, importance, body| {
            let failed = importance == failure_importance;
            let used = index.attribute(body);
            calls += 1;
            if !sessions.contains(session) {
                sessions.insert(session.to_owned());
            }
            if oldest.is_empty() || at < oldest.as_str() {
                at.clone_into(&mut oldest);
            }
            if !used.tool.is_empty() {
                tools
                    .entry(used.tool.clone())
                    .or_default()
                    .add(session, at, failed);
            }
            if let Some(server) = used.server {
                servers.entry(server).or_default().add(session, at, failed);
            }
            for id in used.ids {
                loaded.entry(id).or_default().add(session, at, failed);
            }
        },
    )
    .map_err(|e| failed(&e))?;

    let skills = skill_rows(&scan, &index, &loaded, input.detail);

    let mut report = empty_report(since_days, warnings);
    report.value.window.oldest = (!oldest.is_empty()).then_some(oldest);
    report.value.window.sessions = sessions.len() as u64;
    report.value.window.calls = calls;
    report.value.skills = skills;
    report.value.tools = rows(tools);
    report.value.servers = rows(servers);
    if calls == 0 {
        report.warn(
            Warning::new(
                "context.usage_empty",
                "memory.db",
                "no tool calls were recorded in this window",
            )
            .advisory(),
        );
    }
    Ok(report)
}

fn write_tools(w: &mut impl io::Write, title: &str, rows: &[ToolRow]) -> io::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    writeln!(w, "\n{title}")?;
    for r in rows {
        writeln!(
            w,
            "  {}: {} calls, {} sessions, {} failed",
            r.name, r.calls, r.sessions, r.failures
        )?;
    }
    Ok(())
}

impl WriteHuman for UsageReport {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        let window = &self.window;
        let span = window.since_days.map_or_else(
            || "the whole retained window".to_owned(),
            |d| format!("the last {d}d"),
        );
        writeln!(
            w,
            "Observed {} calls in {} sessions over {span}{}. ivar keeps tool calls for {} days.",
            window.calls,
            window.sessions,
            window
                .oldest
                .as_deref()
                .map_or_else(String::new, |at| format!(
                    ", oldest {}",
                    at.get(..10).unwrap_or(at)
                )),
            window.retention_days,
        )?;
        if !self.skills.is_empty() {
            writeln!(w, "\nSkills (start bytes per invocation, highest first)")?;
            for s in &self.skills {
                let ratio = s
                    .bytes_per_invocation
                    .map_or_else(|| "never".to_owned(), |r| format!("{r}"));
                writeln!(
                    w,
                    "  {}: {} invocations, {} sessions, last used {}, {} start bytes, ratio {ratio}",
                    s.name,
                    s.invocations,
                    s.sessions,
                    s.last_used
                        .as_deref()
                        .map_or("never", |at| at.get(..10).unwrap_or(at)),
                    s.startup_bytes,
                )?;
                if let Some(evidence) = &s.evidence {
                    writeln!(
                        w,
                        "    selection evidence: {}{}",
                        evidence.status,
                        evidence
                            .reason
                            .as_deref()
                            .map_or_else(String::new, |reason| format!(" ({reason})")),
                    )?;
                }
            }
        }
        write_tools(w, "MCP servers", &self.servers)?;
        write_tools(w, "Tools", &self.tools)
    }
}
