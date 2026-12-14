//! Importing what a session consumed from its harness's log. A log that is
//! missing or broken is reported and never fails the caller.

use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::{BufRead, BufReader};

use camino::{Utf8Path, Utf8PathBuf};
use rusqlite::Connection;

use crate::domain::context::pricing::{self, PRICING_VERSION};
use crate::domain::context::usage::{Harness, Parsed};
use crate::domain::session::rfc3339_now;
use crate::providers;
use crate::store::memory::context as snapshots;
use crate::store::memory::telemetry::{self, Load, Totals};

/// Where each harness keeps its logs.
#[derive(Debug, Clone, Default)]
pub(crate) struct Roots {
    pub claude_projects: Option<Utf8PathBuf>,
    pub codex_sessions: Option<Utf8PathBuf>,
    /// The home directory, where the gateway keeps its database by default.
    pub home: Option<Utf8PathBuf>,
}

impl Roots {
    /// The user's own logs. Empty in unit tests, which must not read them.
    pub(crate) fn from_env() -> Self {
        if cfg!(test) {
            return Self::default();
        }
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        let dir = |own: &str, under_home: &str| {
            var(own)
                .map(Utf8PathBuf::from)
                .or_else(|| var("HOME").map(|home| Utf8PathBuf::from(home).join(under_home)))
        };
        Self {
            claude_projects: dir("CLAUDE_CONFIG_DIR", ".claude").map(|d| d.join("projects")),
            codex_sessions: dir("CODEX_HOME", ".codex").map(|d| d.join("sessions")),
            home: var("HOME").map(Utf8PathBuf::from),
        }
    }
}

/// What one import did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Imported {
    Yes,
    /// The log has not grown since the last import.
    Unchanged,
    /// No harness has a log for this session.
    Missing,
    /// A Codex subagent's rollout: its usage belongs to its parent session.
    Subagent,
}

type Logs = Vec<(String, Utf8PathBuf)>;

/// Import the logs of one session. `session_id` is the `ivar` session, empty
/// outside one: it alone says which inventory the session loaded.
pub(crate) fn import(
    conn: &mut Connection,
    roots: &Roots,
    session_id: &str,
    native_session_id: &str,
) -> rusqlite::Result<Imported> {
    // An id is a file name here: anything else is no session.
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if native_session_id.is_empty() || !native_session_id.chars().all(plain) {
        return Ok(Imported::Missing);
    }
    let codex = codex_logs(roots, native_session_id);
    if codex
        .first()
        .and_then(|f| first_line(f))
        .and_then(|l| providers::usage::codex_identity(&l))
        .is_some_and(|(_, parent)| parent.is_some())
    {
        telemetry::delete_session(conn, Harness::Codex.as_str(), native_session_id)?;
        return Ok(Imported::Subagent);
    }
    let mut codex_files: Logs = codex.iter().map(|f| (String::new(), f.clone())).collect();
    if let Some(main) = codex.first() {
        codex_files.extend(codex_subagent_logs(roots, native_session_id, main));
    }
    let found = [
        (
            Harness::ClaudeCode,
            claude_logs(roots, native_session_id)
                .into_iter()
                .map(|f| (String::new(), f))
                .collect::<Logs>(),
        ),
        (Harness::Codex, codex_files),
    ];
    let mut result = Imported::Missing;
    for (harness, files) in found {
        if files.is_empty() {
            continue;
        }
        let fingerprint = fingerprint(&files.iter().map(|(_, f)| f.clone()).collect::<Vec<_>>());
        if telemetry::log_fingerprint(conn, harness.as_str(), native_session_id)?.as_deref()
            == Some(fingerprint.as_str())
        {
            result = Imported::Unchanged;
            continue;
        }
        let parsed = read(harness, &files);
        let totals = totals(harness, session_id, native_session_id, fingerprint, &parsed);
        let loads = loads(conn, session_id)?;
        telemetry::replace(conn, &totals, &parsed.requests, &loads)?;
        result = Imported::Yes;
    }
    Ok(result)
}

/// Each file's path, size and modification time, hashed. The size alone misses
/// a log rewritten to the same length.
fn fingerprint(files: &[Utf8PathBuf]) -> String {
    use std::fmt::Write as _;
    let mut seen = String::new();
    for file in files {
        let meta = std::fs::metadata(file).ok();
        let modified = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        let size = meta.map_or(0, |m| m.len());
        let _ = writeln!(seen, "{file}\0{size}\0{modified}");
    }
    crate::domain::context::source::content_hash(seen.as_bytes())
}

fn entries(dir: &Utf8Path) -> Vec<Utf8PathBuf> {
    dir.read_dir_utf8()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().to_owned())
        .collect()
}

/// `<projects>/<project>/<id>.jsonl` and its subagents' transcripts.
fn claude_logs(roots: &Roots, id: &str) -> Vec<Utf8PathBuf> {
    let Some(projects) = roots.claude_projects.as_deref() else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for project in entries(projects) {
        let main = project.join(format!("{id}.jsonl"));
        if !main.is_file() {
            continue;
        }
        files.push(main);
        let subagents = entries(&project.join(id).join("subagents"));
        files.extend(
            subagents
                .into_iter()
                .filter(|f| f.extension() == Some("jsonl")),
        );
    }
    files
}

/// `<sessions>/<year>/<month>/<day>/rollout-<time>-<id>.jsonl`.
fn codex_logs(roots: &Roots, id: &str) -> Vec<Utf8PathBuf> {
    let Some(sessions) = roots.codex_sessions.as_deref() else {
        return Vec::new();
    };
    let suffix = format!("-{id}.jsonl");
    entries(sessions)
        .iter()
        .flat_map(|year| entries(year))
        .flat_map(|month| entries(&month))
        .flat_map(|day| entries(&day))
        .filter(|f| f.file_name().is_some_and(|n| n.ends_with(&suffix)))
        .collect()
}

/// The first line of `path`, or `None` when it cannot be read.
fn first_line(path: &Utf8Path) -> Option<String> {
    let mut line = String::new();
    BufReader::new(File::open(path).ok()?)
        .read_line(&mut line)
        .ok()?;
    Some(line)
}

/// Every rollout that descends from `parent`, at any depth, each with its
/// own id. Only day directories at or after the parent's are read, and only
/// the first line of each rollout is inspected for parentage.
fn codex_subagent_logs(roots: &Roots, parent: &str, parent_file: &Utf8Path) -> Logs {
    let Some(sessions) = roots.codex_sessions.as_deref() else {
        return Vec::new();
    };
    let day_parts = |day: &Utf8Path| -> Option<(String, String, String)> {
        let month = day.parent()?;
        let year = month.parent()?;
        Some((
            year.file_name()?.to_owned(),
            month.file_name()?.to_owned(),
            day.file_name()?.to_owned(),
        ))
    };
    let Some(since) = parent_file.parent().and_then(day_parts) else {
        return Vec::new();
    };
    let mut children: BTreeMap<String, Logs> = BTreeMap::new();
    for file in entries(sessions)
        .iter()
        .flat_map(|year| entries(year))
        .flat_map(|month| entries(&month))
        .filter(|day| day_parts(day).is_some_and(|date| date >= since))
        .flat_map(|day| entries(&day))
        .filter(|f| {
            f.file_name()
                .is_some_and(|n| n.starts_with("rollout-") && n.ends_with(".jsonl"))
        })
    {
        if let Some((id, Some(of))) =
            first_line(&file).and_then(|l| providers::usage::codex_identity(&l))
        {
            children.entry(of).or_default().push((id, file));
        }
    }
    let mut found = Vec::new();
    let mut queue = VecDeque::from([parent.to_owned()]);
    while let Some(next) = queue.pop_front() {
        for (id, file) in children.remove(&next).unwrap_or_default() {
            queue.push_back(id.clone());
            found.push((id, file));
        }
    }
    found.sort();
    found
}

fn read(harness: Harness, files: &[(String, Utf8PathBuf)]) -> Parsed {
    let mut all = Parsed::default();
    for (agent, file) in files {
        let Ok(handle) = File::open(file) else {
            all.lost_lines += 1;
            continue;
        };
        let mut parsed = providers::usage::parse(harness, BufReader::new(handle).lines());
        if !agent.is_empty() {
            for r in &mut parsed.requests {
                r.agent_id.clone_from(agent);
            }
        }
        all.merge(parsed);
    }
    all
}

fn totals(
    harness: Harness,
    session_id: &str,
    native_session_id: &str,
    log_fingerprint: String,
    parsed: &Parsed,
) -> Totals {
    let requests = &parsed.requests;
    // Known only when every request reported it.
    let all = |pick: fn(&crate::domain::context::usage::Request) -> Option<u64>| {
        (!requests.is_empty())
            .then(|| requests.iter().map(pick).sum::<Option<u64>>())
            .flatten()
    };
    let priced: Option<f64> = (!requests.is_empty())
        .then(|| requests.iter().map(pricing::cost).sum::<Option<f64>>())
        .flatten();
    let (cost_usd, cost_source) = match (parsed.reported_cost_usd, priced) {
        (Some(cost), _) => (Some(cost), "reported"),
        (None, Some(cost)) => (Some(cost), "pricing"),
        (None, None) => (None, "unknown"),
    };
    Totals {
        harness: harness.as_str().to_owned(),
        native_session_id: native_session_id.to_owned(),
        session_id: session_id.to_owned(),
        harness_version: parsed.harness_version.clone(),
        host: parsed.host.clone(),
        requests: requests.len() as u64,
        input: requests.iter().map(|r| r.input).sum(),
        cache_read: all(|r| r.cache_read),
        cache_write: all(|r| r.cache_write),
        output: requests.iter().map(|r| r.output).sum(),
        tool_calls: parsed.tool_calls,
        cost_usd,
        cost_source: cost_source.to_owned(),
        pricing_version: PRICING_VERSION.to_owned(),
        lost_lines: parsed.lost_lines,
        log_fingerprint,
        imported_at: rfc3339_now(),
    }
}

/// What the session's own snapshot says it loaded at start. Matched by session
/// id alone: another session's snapshot is never borrowed.
fn loads(conn: &Connection, session_id: &str) -> rusqlite::Result<Vec<Load>> {
    if session_id.is_empty() {
        return Ok(Vec::new());
    }
    let Some((header, records)) = snapshots::load(conn, session_id)? else {
        return Ok(Vec::new());
    };
    if header.name.is_some() {
        return Ok(Vec::new());
    }
    Ok(records
        .into_iter()
        .filter(|r| r.counted && r.part != "body")
        .map(|r| Load {
            source_id: r.id,
            observability: "inferred".to_owned(),
            tokens: r.tokens,
        })
        .collect())
}

#[cfg(test)]
#[path = "../../../tests/unit/action/context/usage.rs"]
mod tests;
