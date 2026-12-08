//! The capture spool and the provider hooks that fill it. Read-only: nothing
//! is drained, renamed or written here.

use std::time::{Duration, SystemTime};

use crate::action::memory::consolidate::state::read_state as read_consolidate_state;
use crate::action::memory::drain::{DrainState, read_state};
use crate::action::memory::sweep::read_state as read_sweep_state;
use crate::domain::context::pricing;
use crate::domain::provider::Provider;
use crate::infra::fs;
use crate::providers;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::memory::retention::{
    SESSION_RETENTION_DAYS, cutoff_before, oldest_session_last_observation,
};
use crate::store::memory::spool;

use crate::domain::finding::Finding;

const ORPHAN_AFTER: Duration = Duration::from_secs(3600);
const DROP_REPORTED_FOR: Duration = Duration::from_secs(7 * 24 * 3600);
const RETENTION_GRACE_DAYS: u64 = 7;
const RETENTION_OVERDUE_AFTER_DAYS: u64 = SESSION_RETENTION_DAYS + RETENTION_GRACE_DAYS;

pub(super) fn memory_capture_diagnoses(layout: &Layout, manifest: &Manifest) -> Vec<Finding> {
    let mut findings = spool_diagnoses(layout);
    if manifest.memory_capture() {
        findings.extend(missing_hook_diagnoses(layout, manifest));
    }
    findings
}

/// The price table is only as current as the binary.
pub(super) fn pricing_diagnosis(telemetry: bool, now_epoch_secs: u64) -> Option<Finding> {
    let now = i64::try_from(now_epoch_secs).unwrap_or(i64::MAX);
    (telemetry && pricing::is_stale(now)).then(|| {
        Finding::new(
            "context.pricing_stale",
            "context costs",
            format!(
                "the price table dates from {} and is more than {} days old",
                pricing::PRICING_VERSION,
                pricing::STALE_AFTER_DAYS
            ),
            "Update `ivar`; until then treat estimated costs as old prices.",
        )
    })
}

/// The opt-in gateway: a missing database or an unexpected schema is reported
/// and never fatal. Reads the gateway database read-only and imports nothing.
pub(super) fn gateway_diagnoses(manifest: &Manifest) -> Vec<Finding> {
    if !manifest.context_telemetry() || manifest.context_gateway().is_none() {
        return Vec::new();
    }
    let path = crate::action::context::gateway::configured_path(
        manifest,
        &crate::action::context::usage::Roots::from_env(),
    );
    let read = path
        .as_deref()
        .map_or(crate::store::omnirouter::Read::Missing, |p| {
            crate::store::omnirouter::read(p)
        });
    match read {
        crate::store::omnirouter::Read::Data(_) => Vec::new(),
        crate::store::omnirouter::Read::Missing => vec![Finding::new(
            "context.gateway_missing",
            "context.gateway",
            "`context.gateway` is set but the OmniRouter database was not found",
            "Start OmniRouter, or set `context.path` in `ivar.json` to its database.",
        )],
        crate::store::omnirouter::Read::Gap(gaps) => vec![Finding::new(
            "context.measurement_gap",
            "context.gateway",
            format!(
                "the OmniRouter database lacks {}; its usage is not imported",
                gaps.join(", ")
            ),
            format!(
                "Use OmniRouter {}, the version the importer was verified against.",
                crate::domain::context::gateway::VERIFIED_VERSION
            ),
        )],
    }
}

fn spool_diagnoses(layout: &Layout) -> Vec<Finding> {
    let dir = layout.memory_spool_dir();
    let mut findings = Vec::new();
    for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let waiting = matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("jsonl" | "draining")
        );
        let age = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok());
        if waiting && age.is_some_and(|age| age > ORPHAN_AFTER) {
            findings.push(Finding::new(
                "memory.spool_orphan",
                path.display().to_string(),
                format!(
                    "`{}` has waited more than an hour to be drained",
                    path.display()
                ),
                "Run `ivar memory status` to drain it.".to_owned(),
            ));
        }
    }
    let dropped = spool::dropped_count(&dir);
    if dropped > 0 {
        findings.push(Finding::new(
            "memory.spool_dropped",
            "capture spool",
            format!(
                "{dropped} events were dropped since the last drain \
                 because a session spool reached 8 MiB"
            ),
            "Run `ivar memory status` (or keep `ivar graph mcp` running) so a drain \
             acknowledges them; a session with no drain loses events above 8 MiB."
                .to_owned(),
        ));
    }
    let state = read_state(layout);
    if dropped == 0 {
        findings.extend(acknowledged_drop_diagnosis(&state));
    }
    if let Some(error) = state.last_error {
        findings.push(Finding::new(
            "memory.drain_failed",
            "capture spool",
            format!("the last drain of the capture spool failed: {error}"),
            "Run `ivar memory status`; if the error repeats, \
             read the database findings of `ivar doctor`."
                .to_owned(),
        ));
    }
    if let Some(error) = read_sweep_state(layout).last_error {
        findings.push(Finding::new(
            "memory.sweep_failed",
            "session retention",
            format!("the last retention sweep failed: {error}"),
            "Run `ivar memory status`; if the error repeats, \
             read the database findings of `ivar doctor`."
                .to_owned(),
        ));
    }
    if let Some(error) = read_consolidate_state(layout).last_error {
        findings.push(Finding::new(
            "memory.consolidate_failed",
            "session consolidation",
            format!("the last consolidation of session pages failed: {error}"),
            "Run `ivar memory status`; if the error repeats, \
             read the database findings of `ivar doctor`."
                .to_owned(),
        ));
    }
    if oldest_session_is_overdue(layout) {
        findings.push(Finding::new(
            "memory.retention_overdue",
            "session retention",
            format!(
                "session observations older than {RETENTION_OVERDUE_AFTER_DAYS} days are still stored"
            ),
            "Keep `ivar graph mcp` running; \
             its leader deletes expired session observations hourly."
                .to_owned(),
        ));
    }
    findings
}

fn oldest_session_is_overdue(layout: &Layout) -> bool {
    let Some(oldest) = oldest_session_last_observation(layout.memory_db().as_std_path()) else {
        return false;
    };
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    oldest < cutoff_before(now, RETENTION_OVERDUE_AFTER_DAYS)
}

fn acknowledged_drop_diagnosis(state: &DrainState) -> Option<Finding> {
    let last_drop = state.dropped_last_epoch_secs?;
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()?
        .as_secs();
    (now.saturating_sub(last_drop) <= DROP_REPORTED_FOR.as_secs()).then(|| {
        Finding::new(
            "memory.spool_dropped",
            "capture spool",
            format!(
                "{} events were dropped in total, most recently within 7 days, \
                 because a session spool reached 8 MiB",
                state.dropped_total
            ),
            "Keep a drain running (`ivar graph mcp` or `ivar memory status`) and check how \
             long sessions run; the finding clears after 7 days without new drops."
                .to_owned(),
        )
    })
}

fn missing_hook_diagnoses(layout: &Layout, manifest: &Manifest) -> Vec<Finding> {
    let mut findings = Vec::new();
    for provider in manifest.providers().available() {
        let present = match provider {
            Provider::ClaudeCode | Provider::T3 => {
                fs::read_text(&layout.root().join(Provider::CLAUDE_SETTINGS))
                    .ok()
                    .flatten()
                    .is_some_and(|text| text.contains("ivar memory capture"))
            }
            Provider::OpenCode | Provider::Omp => providers::capture_artifacts(*provider)
                .iter()
                .all(|artifact| layout.root().join(&artifact.relative_path).is_file()),
            Provider::Codex => fs::read_text(&layout.root().join(Provider::CODEX_HOOKS))
                .ok()
                .flatten()
                .is_some_and(|text| text.contains("ivar memory capture")),
        };
        if !present {
            findings.push(Finding::new(
                "provider.capture_hook_missing",
                provider.to_string(),
                format!("{provider} has no session capture hook although `memory.capture` is on"),
                "Run `ivar sync` to install it, or set `memory.capture` to false in `ivar.json`."
                    .to_owned(),
            ));
        }
    }
    findings
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/hall/doctor/memory.rs"]
mod tests;
