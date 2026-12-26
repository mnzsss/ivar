//! Every `ivar doctor` run is recorded in `memory.db`, and `--since` compares
//! this run with an earlier one. Only codes, subjects, severities and an
//! evidence hash are kept.

use std::io;

use serde::Serialize;

use crate::domain::context::diagnosis::{self, Key};
use crate::domain::context::semantic;
use crate::domain::finding::Finding;
use crate::domain::session::{rfc3339_from_epoch_secs, rfc3339_now};
use crate::error::Failure;
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::memory::db::MemoryDb;
use crate::store::memory::findings_history::{self as store, Baseline, Recorded, Run};
use crate::store::memory::schema::MEMORY_SCHEMA_VERSION;

use super::DoctorOutcome;

/// The codes whose checks need the context inventory, which a hall with no
/// supporting provider never builds.
const INVENTORY_CODES: &[&str] = &[
    "context.size",
    "context.duplicate",
    "context.near_duplicate",
    "context.scope_overlap",
    "context.reference_broken",
    "context.symlink_outside",
    "context.data_imperative",
    "context.budget",
    "context.measurement_gap",
    "context.unused",
    "context.skill_format",
    "context.skill_directory",
    "context.skill_collision",
    "context.skill_budget",
];

/// What changed since the baseline run.
#[derive(Debug, Clone, Serialize)]
pub struct SinceReport {
    /// The run compared against; `None` when no recorded run matches, in which
    /// case nothing can be told apart and `--strict` falls back to failing on
    /// every warning.
    pub baseline: Option<Run>,
    pub resolved: Vec<Key>,
    pub persistent: Vec<Key>,
    pub new: Vec<Key>,
    pub not_evaluable: Vec<Key>,
}

impl SinceReport {
    pub(super) fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        let Some(run) = &self.baseline else {
            return writeln!(
                w,
                "Since: no earlier run matches, so no finding can be called new or resolved."
            );
        };
        writeln!(
            w,
            "Since run {} ({}): {} resolved, {} persistent, {} new, {} not evaluable.",
            run.id,
            run.at,
            self.resolved.len(),
            self.persistent.len(),
            self.new.len(),
            self.not_evaluable.len()
        )?;
        for (label, keys) in [
            ("new", &self.new),
            ("resolved", &self.resolved),
            ("not evaluable", &self.not_evaluable),
        ] {
            for key in keys {
                writeln!(w, "  {label}: {} ({})", key.code, key.subject)?;
            }
        }
        Ok(())
    }
}

/// Read `--since`: `last`, a run id or a `YYYY-MM-DD` date.
pub(super) fn parse_baseline(value: &str) -> Result<Baseline, Failure> {
    let value = value.trim();
    if value == "last" {
        return Ok(Baseline::Last);
    }
    if let Ok(id) = value.parse::<i64>() {
        return Ok(Baseline::Run(id));
    }
    let bytes = value.as_bytes();
    let date = bytes.len() == 10
        && bytes.iter().enumerate().all(|(i, b)| {
            if matches!(i, 4 | 7) {
                *b == b'-'
            } else {
                b.is_ascii_digit()
            }
        });
    if date {
        return Ok(Baseline::Date(value.to_owned()));
    }
    Err(Failure::blocked(
        "doctor.since_invalid",
        format!("`{value}` is not `last`, a run id or a YYYY-MM-DD date"),
    ))
}

/// Compare with the baseline, then record this run. The baseline is read
/// first so `last` means the run before this one. A history that cannot be
/// opened leaves the run unrecorded and the comparison empty; it never fails
/// the diagnosis.
pub(super) fn record_and_compare(
    layout: &Layout,
    outcome: &mut DoctorOutcome,
    baseline: Option<&Baseline>,
    inventory_ran: bool,
    semantic_ran: bool,
) {
    let path = layout.memory_db();
    if !path.exists() {
        outcome.since = baseline.map(|_| empty_report());
        return;
    }
    // Only a database this ivar already owns and that holds nothing foreign:
    // opening one that does not would migrate it or drop what an older ivar
    // left in it, and doctor leaves both to the commands that do that on
    // purpose.
    let current = MemoryDb::inspect(path.as_std_path()).is_ok_and(|inspection| {
        inspection.schema_version == MEMORY_SCHEMA_VERSION && !inspection.polluted
    });
    let opened = current
        .then(|| MemoryDb::open(path.as_std_path()).ok())
        .flatten();
    let Some(mut db) = opened else {
        outcome.since = baseline.map(|_| empty_report());
        return;
    };
    let keys: Vec<Key> = outcome.findings.iter().map(Key::of).collect();
    if let Some(baseline) = baseline {
        let loaded = store::load(db.conn(), baseline).ok().flatten();
        outcome.since = Some(match loaded {
            None => empty_report(),
            Some((run, before)) => {
                // A semantic code is evaluable only in a `--semantic` run that
                // got an answer: without one it is not resolved, just unknown.
                let since = diagnosis::classify(&before, &keys, |code| {
                    if semantic::CODES.contains(&code) {
                        semantic_ran
                    } else {
                        inventory_ran || !INVENTORY_CODES.contains(&code)
                    }
                });
                outcome.new_warnings = outcome
                    .findings
                    .iter()
                    .filter(|f| {
                        f.severity == crate::domain::finding::Severity::Warning
                            && since.new.contains(&Key::of(f))
                    })
                    .count();
                SinceReport {
                    baseline: Some(run),
                    resolved: since.resolved,
                    persistent: since.persistent,
                    new: since.new,
                    not_evaluable: since.not_evaluable,
                }
            }
        });
    }
    let now = crate::action::memory::drain::epoch_secs_now();
    let cutoff = rfc3339_from_epoch_secs(now.saturating_sub(store::RETENTION_DAYS * 86_400) as f64);
    let run = Run {
        id: 0,
        at: rfc3339_now(),
        manifest_hash: manifest_hash(layout),
        ivar_version: env!("CARGO_PKG_VERSION").to_owned(),
    };
    let recorded: Vec<Recorded<'_>> = outcome
        .findings
        .iter()
        .zip(&keys)
        .map(|(finding, key): (&Finding, &Key)| Recorded {
            key,
            severity: finding.severity.as_str(),
        })
        .collect();
    outcome.run = store::record(db.conn_mut(), &run, &recorded, &cutoff).ok();
}

fn empty_report() -> SinceReport {
    SinceReport {
        baseline: None,
        resolved: Vec::new(),
        persistent: Vec::new(),
        new: Vec::new(),
        not_evaluable: Vec::new(),
    }
}

/// The hash of `ivar.json`, so a run says which hall config it saw.
fn manifest_hash(layout: &Layout) -> String {
    fs::read_bytes(&layout.manifest())
        .ok()
        .flatten()
        .map_or_else(String::new, |bytes| {
            crate::domain::context::content_hash(&bytes)
        })
}
