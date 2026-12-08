//! The opt-in gateway source: OmniRouter's usage totals, stored beside the
//! harness telemetry and tied to no `ivar` session. OmniRouter does not carry
//! an id that links its sessions to ours, and ivar correlates by id only, so
//! every imported row keeps an empty session id.

use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use rusqlite::Connection;
use serde::Serialize;

use crate::domain::capability::{ContextCapability, GATEWAY_IMPORTER};
use crate::domain::context::gateway::{
    ATTRIBUTION, Dump, METHOD, OMNIROUTER, TOKENIZER, VERIFIED_VERSION,
};
use crate::domain::context::pricing::PRICING_VERSION;
use crate::domain::context::usage::Request;
use crate::domain::session::rfc3339_now;
use crate::error::WriteHuman;
use crate::store::manifest::{GatewayConfig, Manifest};
use crate::store::memory::telemetry::{self, Totals};
use crate::store::omnirouter::{self, Read};

/// `~/.omniroute/storage.sqlite`.
const DEFAULT_PATH: &str = ".omniroute/storage.sqlite";

/// Where the configured gateway keeps its database; `None` when the hall did
/// not opt in, or the default location cannot be known.
pub(crate) fn configured_path(manifest: &Manifest) -> Option<Utf8PathBuf> {
    let config = manifest.context_gateway()?;
    resolve(&config, home().as_deref())
}

fn home() -> Option<Utf8PathBuf> {
    // The user's own database: unit tests must not read it.
    if cfg!(test) {
        return None;
    }
    std::env::var("HOME")
        .ok()
        .filter(|h| !h.is_empty())
        .map(Utf8PathBuf::from)
}

fn resolve(config: &GatewayConfig, home: Option<&Utf8Path>) -> Option<Utf8PathBuf> {
    match config.path.as_deref() {
        Some(path) => match path.strip_prefix("~/") {
            Some(rest) => home.map(|h| h.join(rest)),
            None => Some(Utf8PathBuf::from(path)),
        },
        None => home.map(|h| h.join(DEFAULT_PATH)),
    }
}

/// What one import did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Status {
    Imported {
        sessions: usize,
    },
    /// There is no database. Reported, never fatal.
    Missing,
    /// A table or column is absent; nothing was imported.
    Gap(Vec<String>),
}

impl Status {
    pub(crate) const fn as_str(&self) -> &'static str {
        match self {
            Self::Imported { .. } => "imported",
            Self::Missing => "missing",
            Self::Gap(_) => "measurement_gap",
        }
    }
}

/// Read the gateway at `path` and store its totals. A gateway that is
/// missing or has an unexpected schema stores nothing and is not an error.
pub(crate) fn import(conn: &mut Connection, path: Option<&Utf8Path>) -> rusqlite::Result<Status> {
    let Some(path) = path else {
        return Ok(Status::Missing);
    };
    match omnirouter::read(path) {
        Read::Missing => Ok(Status::Missing),
        Read::Gap(gaps) => Ok(Status::Gap(gaps)),
        Read::Data(dump) => store(conn, &dump),
    }
}

fn store(conn: &mut Connection, dump: &Dump) -> rusqlite::Result<Status> {
    let now = rfc3339_now();
    let version = dump
        .schema_version
        .as_deref()
        .map_or_else(|| "unknown".to_owned(), |v| format!("migration {v}"));
    for session in &dump.sessions {
        let sum = |pick: fn(&crate::domain::context::gateway::ModelUsage) -> u64| {
            session.models.iter().map(pick).sum::<u64>()
        };
        let totals = Totals {
            harness: OMNIROUTER.to_owned(),
            native_session_id: session.id.clone(),
            session_id: String::new(),
            harness_version: Some(version.clone()),
            host: session.client.clone(),
            requests: sum(|m| m.requests),
            input: sum(|m| m.input),
            cache_read: Some(sum(|m| m.cache_read)),
            cache_write: Some(sum(|m| m.cache_write)),
            output: sum(|m| m.output),
            tool_calls: None,
            cost_usd: None,
            cost_source: "unknown".to_owned(),
            pricing_version: PRICING_VERSION.to_owned(),
            lost_lines: 0,
            log_bytes: 0,
            imported_at: now.clone(),
        };
        let requests: Vec<Request> = session
            .models
            .iter()
            .map(|m| Request {
                agent_id: String::new(),
                request_id: m.key(),
                model: Some(m.model.clone()),
                at: m.at.clone(),
                input: m.input,
                cache_read: Some(m.cache_read),
                cache_write: Some(m.cache_write),
                cache_write_1h: None,
                output: m.output,
                ..Request::default()
            })
            .collect();
        telemetry::replace(conn, &totals, &requests, &[])?;
    }
    Ok(Status::Imported {
        sessions: dump.sessions.len(),
    })
}

/// The gateway source in `ivar context report`.
#[derive(Debug, Clone, Serialize)]
pub struct GatewayReport {
    pub source: &'static str,
    pub method: &'static str,
    /// Always `unattributed` in M1: no totals are tied to an `ivar` session.
    pub attribution: &'static str,
    /// Whose tokenizer counted. Not comparable with `o200k` estimates.
    pub tokenizer: &'static str,
    pub capability: ContextCapability,
    pub verified_version: &'static str,
    pub status: &'static str,
    /// `table.column` entries the gateway database lacks.
    pub gaps: Vec<String>,
    pub sessions: Vec<GatewaySession>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GatewaySession {
    pub id: String,
    pub client: Option<String>,
    pub requests: u64,
    pub models: Vec<GatewayModel>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GatewayModel {
    /// What the gateway routed to, as `provider/model`.
    pub route: String,
    pub model: Option<String>,
    pub input: u64,
    pub cache_read: Option<u64>,
    pub cache_written: Option<u64>,
    pub output: u64,
}

pub(crate) fn report(conn: &Connection, status: &Status) -> rusqlite::Result<GatewayReport> {
    let mut sessions = Vec::new();
    for t in telemetry::totals_of(conn, OMNIROUTER)? {
        let models = telemetry::requests(conn, OMNIROUTER, &t.native_session_id)?
            .into_iter()
            .map(|r| GatewayModel {
                route: r.request_id,
                model: r.model,
                input: r.input,
                cache_read: r.cache_read,
                cache_written: r.cache_write,
                output: r.output,
            })
            .collect();
        sessions.push(GatewaySession {
            id: t.native_session_id,
            client: t.host,
            requests: t.requests,
            models,
        });
    }
    Ok(GatewayReport {
        source: OMNIROUTER,
        method: METHOD,
        attribution: ATTRIBUTION,
        tokenizer: TOKENIZER,
        capability: GATEWAY_IMPORTER,
        verified_version: VERIFIED_VERSION,
        status: status.as_str(),
        gaps: match status {
            Status::Gap(gaps) => gaps.clone(),
            _ => Vec::new(),
        },
        sessions,
    })
}

impl WriteHuman for GatewayReport {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(
            w,
            "Gateway OmniRouter: {} — {}",
            self.capability.state.as_str(),
            self.capability.detail
        )?;
        match self.status {
            "missing" => return writeln!(w, "  no gateway database was found; nothing imported"),
            "measurement_gap" => {
                return writeln!(
                    w,
                    "  context.measurement_gap: the database lacks {}; nothing imported",
                    self.gaps.join(", ")
                );
            }
            _ => {}
        }
        writeln!(
            w,
            "  counts come from the provider's tokenizer: never compare them with `o200k` estimates"
        )?;
        for s in &self.sessions {
            writeln!(
                w,
                "  gateway session {} ({}): {} requests, not attributed to an ivar session",
                s.id,
                s.client.as_deref().unwrap_or("client unknown"),
                s.requests
            )?;
            for m in &s.models {
                writeln!(
                    w,
                    "    {}: {} input, {} output (provider tokenizer)",
                    m.model.as_deref().unwrap_or(&m.route),
                    m.input,
                    m.output
                )?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/context/gateway.rs"]
mod tests;
