//! `ivar context forget`: delete what the context module stores.

use std::io;

use serde::Serialize;

use crate::action::{Ctx, discover_hall};
use crate::error::{Failure, Outcome, Report, WriteHuman};
use crate::store::memory::context as store;
use crate::store::memory::db::MemoryDb;
use crate::store::memory::task_attempts;
use crate::store::memory::telemetry;

#[derive(Debug, Clone, Default)]
pub struct ForgetInput {
    /// Delete only this snapshot.
    pub snapshot: Option<String>,
    /// Delete only telemetry.
    pub telemetry: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ForgetReport {
    pub snapshots: usize,
    /// Imported sessions.
    pub telemetry: usize,
    /// Optimizer proposals, with their backups.
    pub proposals: usize,
    /// Whether the `ivar doctor --semantic` cache was there and is deleted.
    pub semantic_cache: bool,
}

/// With no flag, delete everything.
pub fn run(ctx: &Ctx, input: &ForgetInput) -> Outcome<ForgetReport> {
    let layout = discover_hall(ctx)?;
    let everything = input.snapshot.is_none() && !input.telemetry;
    let (mut snapshots, mut sessions) = (0, 0);
    if layout.memory_db().exists() {
        let failed =
            |e: &dyn std::fmt::Display| Failure::failed("context.snapshot_failed", e.to_string());
        let db = MemoryDb::open(layout.memory_db().as_std_path()).map_err(|e| failed(&e))?;
        if everything || input.snapshot.is_some() {
            snapshots =
                store::forget(db.conn(), input.snapshot.as_deref()).map_err(|e| failed(&e))?;
            // The attempts bound to a task go with its `agent:<feature>/<task>` snapshot.
            let task = input
                .snapshot
                .as_deref()
                .map(|name| name.strip_prefix("agent:").unwrap_or(name));
            task_attempts::forget(db.conn(), task).map_err(|e| failed(&e))?;
        }
        if everything || input.telemetry {
            sessions = telemetry::forget(db.conn()).map_err(|e| failed(&e))?;
        }
    }
    if let Some(name) = input.snapshot.as_deref()
        && snapshots == 0
    {
        return Err(Failure::blocked(
            "context.unknown_snapshot",
            format!("there is no snapshot `{name}`"),
        ));
    }
    // Proposals first, then the cache: the cache's removal drops
    // `.ivar/context/` once it is empty.
    let proposals = if everything {
        crate::store::context_proposals::forget(&layout)?
    } else {
        0
    };
    let semantic_cache = everything && crate::store::context_semantic::forget(&layout)?;
    Ok(Report::new(ForgetReport {
        snapshots,
        telemetry: sessions,
        proposals,
        semantic_cache,
    }))
}

impl WriteHuman for ForgetReport {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(
            w,
            "Deleted {} snapshots and the telemetry of {} sessions.",
            self.snapshots, self.telemetry
        )?;
        if self.proposals > 0 {
            writeln!(
                w,
                "Deleted {} optimizer proposals and their backups.",
                self.proposals
            )?;
        }
        if self.semantic_cache {
            writeln!(w, "Deleted the `ivar doctor --semantic` cache.")?;
        }
        Ok(())
    }
}
