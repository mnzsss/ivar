//! Time per feature: observed duration, waiting and rework, as closed
//! intervals in UTC seconds. Pure: it reads nothing and never asks for "now".
//!
//! Duration is elapsed time between recorded events. It does not claim human
//! or model work.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::domain::feature::{CheckpointKind, RunProvenance, RunReceipt};
use crate::domain::session::epoch_secs_from_rfc3339;

pub const RULE: &str = "elapsed seconds between recorded run events, overlaps counted once; \
an open run ends at its last recorded event; waiting runs from blocked, paused or diverged \
to resumed, interrupted or terminated; rework spans the first to the last dated request of \
a retried task attempt inside a run, minus waiting; no inference of human or model work";

pub const NO_RUN: &str = "no_run";
pub const RUN_OPEN: &str = "run_open";
pub const RUN_DATES_INVALID: &str = "run_dates_invalid";
pub const RUN_LEGACY_IMPORT: &str = "run_legacy_import";
pub const REWORK_UNATTRIBUTED: &str = "rework_unattributed";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FeatureTime {
    pub observed_seconds: Option<u64>,
    pub waiting_seconds: Option<u64>,
    pub rework_seconds: Option<u64>,
    pub unclassified_seconds: Option<u64>,
    pub open_intervals: u32,
    pub rule: &'static str,
}

/// One retried attempt (attempt > 1) of a task of the feature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retry {
    /// The dates of the requests of its agent; `None` when no agent can be
    /// tied to the attempt without ambiguity (Codex, unbound, shared).
    pub dates: Option<Vec<String>>,
}

/// What was measured and the gaps that limit it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Measured {
    pub time: FeatureTime,
    pub gaps: Vec<&'static str>,
}

type Span = (i64, i64);

/// Measure the time of a feature from its runs. `retries` is `None` when the
/// task attempts could not be read.
#[must_use]
pub fn measure(runs: &[RunReceipt], retries: Option<&[Retry]>) -> Measured {
    let mut gaps: Vec<&'static str> = Vec::new();
    let mut gap = |code: &'static str| {
        if !gaps.contains(&code) {
            gaps.push(code);
        }
    };
    let mut open_intervals = 0u32;
    let mut observed: Vec<Span> = Vec::new();
    let mut waiting: Vec<Span> = Vec::new();
    if runs.is_empty() {
        gap(NO_RUN);
    }
    for run in runs {
        if run.provenance == RunProvenance::LegacyImport {
            gap(RUN_LEGACY_IMPORT);
            continue;
        }
        let Some(span) = run_span(run, &mut open_intervals, &mut gap) else {
            gap(RUN_DATES_INVALID);
            continue;
        };
        observed.push(span);
        waiting.extend(waits(run, span, &mut gap));
    }
    let observed = union(observed);
    let waiting = union(intersect(&union(waiting), &observed));
    let has_run = !observed.is_empty();
    let rework = rework(retries, &observed, &waiting, &mut gap);
    let observed_s = (has_run).then(|| total(&observed));
    let waiting_s = observed_s.map(|_| total(&waiting));
    let rework_s = observed_s.and_then(|_| rework.as_deref().map(total));
    let unclassified = observed_s
        .zip(waiting_s)
        .zip(rework_s)
        .map(|((o, w), r)| o.saturating_sub(w).saturating_sub(r));
    Measured {
        time: FeatureTime {
            observed_seconds: observed_s,
            waiting_seconds: waiting_s,
            rework_seconds: rework_s,
            unclassified_seconds: unclassified,
            open_intervals,
            rule: RULE,
        },
        gaps,
    }
}

fn secs(text: &str) -> Option<i64> {
    epoch_secs_from_rfc3339(text)
}

/// The closed span of a run, or `None` when its dates cannot be trusted.
fn run_span(run: &RunReceipt, open: &mut u32, gap: &mut impl FnMut(&'static str)) -> Option<Span> {
    let start = secs(&run.started_at)?;
    let end = if run.status.is_terminal() {
        secs(run.terminated_at.as_deref()?)?
    } else {
        // Never "until now": the last recorded event closes an open run.
        *open += 1;
        gap(RUN_OPEN);
        let mut last = secs(&run.updated_at)?;
        for at in run.checkpoints.iter().filter_map(|c| secs(&c.at)) {
            last = last.max(at);
        }
        last
    };
    (end >= start).then_some((start, end))
}

/// The waiting spans of one run, clipped to the run.
fn waits(run: &RunReceipt, span: Span, gap: &mut impl FnMut(&'static str)) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut since: Option<i64> = None;
    for checkpoint in &run.checkpoints {
        let Some(at) = secs(&checkpoint.at) else {
            gap(RUN_DATES_INVALID);
            continue;
        };
        match checkpoint.kind {
            CheckpointKind::Blocked | CheckpointKind::Paused | CheckpointKind::Diverged => {
                since.get_or_insert(at);
            }
            CheckpointKind::Resumed | CheckpointKind::Interrupted | CheckpointKind::Terminated => {
                if let Some(from) = since.take() {
                    if at >= from {
                        spans.push((from, at));
                    } else {
                        gap(RUN_DATES_INVALID);
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(from) = since {
        spans.push((from, span.1));
    }
    spans
        .into_iter()
        .filter_map(|(a, b)| {
            let (a, b) = (a.max(span.0), b.min(span.1));
            (a <= b).then_some((a, b))
        })
        .collect()
}

/// The rework spans, or `None` when any retry cannot be attributed.
fn rework(
    retries: Option<&[Retry]>,
    observed: &[Span],
    waiting: &[Span],
    gap: &mut impl FnMut(&'static str),
) -> Option<Vec<Span>> {
    let Some(retries) = retries else {
        gap(REWORK_UNATTRIBUTED);
        return None;
    };
    let mut spans = Vec::new();
    let mut attributed = true;
    for retry in retries {
        // A date that does not parse leaves the retry unattributed.
        let dates: Option<Vec<i64>> = retry
            .dates
            .as_ref()
            .and_then(|d| d.iter().map(|t| secs(t)).collect());
        let Some(mut inside) = dates.map(|d| {
            d.into_iter()
                .filter(|t| observed.iter().any(|(a, b)| a <= t && t <= b))
                .collect::<Vec<_>>()
        }) else {
            attributed = false;
            continue;
        };
        inside.sort_unstable();
        inside.dedup();
        match (inside.first(), inside.last()) {
            (Some(&a), Some(&b)) if inside.len() >= 2 => spans.push((a, b)),
            _ => attributed = false,
        }
    }
    if !attributed {
        gap(REWORK_UNATTRIBUTED);
        return None;
    }
    // Only observed time counts: a gap between two runs is not rework.
    Some(subtract(&intersect(&union(spans), observed), waiting))
}

fn total(spans: &[Span]) -> u64 {
    spans.iter().map(|(a, b)| (b - a).unsigned_abs()).sum()
}

fn union(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort_unstable();
    let mut out: Vec<Span> = Vec::new();
    for (a, b) in spans {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// Both inputs are unions (sorted, disjoint).
fn intersect(left: &[Span], right: &[Span]) -> Vec<Span> {
    let mut out = Vec::new();
    for &(a, b) in left {
        for &(c, d) in right {
            let (lo, hi) = (a.max(c), b.min(d));
            if lo <= hi {
                out.push((lo, hi));
            }
        }
    }
    out
}

fn subtract(from: &[Span], minus: &[Span]) -> Vec<Span> {
    let mut out = Vec::new();
    for &(a, b) in from {
        let mut cursor = a;
        for &(c, d) in minus.iter().filter(|(c, d)| *d > a && *c < b) {
            if c > cursor {
                out.push((cursor, c));
            }
            cursor = cursor.max(d);
        }
        if cursor < b {
            out.push((cursor, b));
        }
    }
    out
}

/// Group request dates by agent, for retries.
#[must_use]
pub fn dates_by_agent(rows: &[(String, String, String)]) -> BTreeMap<String, (usize, Vec<String>)> {
    let mut by: BTreeMap<String, (std::collections::BTreeSet<&str>, Vec<String>)> = BTreeMap::new();
    for (native, agent, at) in rows.iter().filter(|r| !r.1.is_empty()) {
        let slot = by.entry(agent.clone()).or_default();
        slot.0.insert(native);
        slot.1.push(at.clone());
    }
    by.into_iter()
        .map(|(k, (n, d))| (k, (n.len(), d)))
        .collect()
}

#[cfg(test)]
#[path = "../../../../../tests/unit/action/context/report_feature_time.rs"]
mod tests;
