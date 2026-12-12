//! `ivar memory repair`: rebuilds the FTS5 indexes of `memory.db`. Deletes nothing.

use std::io;

use serde::Serialize;

use crate::action::graph::split_failure;
use crate::action::{Ctx, discover_hall};
use crate::error::{Failure, FixAction, Outcome, Report, WriteHuman};
use crate::infra::fs;
use crate::store::memory::db::MemoryDb;
use crate::store::memory::schema::FTS_TABLES;
use crate::store::memory::split::finish_legacy_move;

#[derive(Debug, Clone, Serialize)]
pub struct MemoryRepairOutcome {
    pub rebuilt: Vec<String>,
    pub verdict: String,
}

/// Rebuilds and checks every FTS5 index while holding `memory.lock`.
///
/// # Errors
///
/// `memory.repair_failed` when the database cannot be opened or rebuilt, or
/// when `quick_check` is not `ok` afterwards.
pub fn repair(ctx: &Ctx) -> Outcome<MemoryRepairOutcome> {
    let layout = discover_hall(ctx)?;
    finish_legacy_move(&layout).map_err(|error| split_failure(&layout, error))?;
    let _lock = fs::lock_exclusive(&layout.memory_lock())?;
    let failed = |what: String| {
        Failure::failed("memory.repair_failed", what).fix(FixAction::unsafe_(
            "memory.repair_clean",
            "Run `ivar memory clean`, which deletes every observation, \
             then `ivar memory status`.",
        ))
    };
    let mut db = MemoryDb::open(layout.memory_db().as_std_path())
        .map_err(|error| failed(format!("could not open the memory database: {error}")))?;
    let rows = db
        .rebuild_fts()
        .map_err(|error| failed(format!("could not rebuild the full-text indexes: {error}")))?;
    let verdict = rows.join("; ");
    if rows != ["ok"] {
        return Err(failed(format!(
            "the memory database is still damaged after the rebuild ({} quick_check rows): {verdict}",
            rows.len()
        )));
    }
    Ok(Report::new(MemoryRepairOutcome {
        rebuilt: FTS_TABLES.iter().map(|table| (*table).to_owned()).collect(),
        verdict,
    }))
}

impl WriteHuman for MemoryRepairOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(w, "Rebuilt {}", self.rebuilt.join(", "))?;
        writeln!(w, "quick_check: {}", self.verdict)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/memory/repair.rs"]
mod tests;
