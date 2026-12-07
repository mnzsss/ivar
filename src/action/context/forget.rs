//! `ivar context forget`: delete what the context module stores.

use std::io;

use serde::Serialize;

use crate::action::{Ctx, discover_hall};
use crate::error::{Failure, Outcome, Report, WriteHuman};
use crate::store::memory::context as store;
use crate::store::memory::db::MemoryDb;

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
    /// No telemetry is stored yet.
    pub telemetry: usize,
}

/// With no flag, delete everything.
pub fn run(ctx: &Ctx, input: &ForgetInput) -> Outcome<ForgetReport> {
    let layout = discover_hall(ctx)?;
    let wants_snapshots = input.snapshot.is_some() || !input.telemetry;
    let mut snapshots = 0;
    if wants_snapshots && layout.memory_db().exists() {
        let failed =
            |e: &dyn std::fmt::Display| Failure::failed("context.snapshot_failed", e.to_string());
        let db = MemoryDb::open(layout.memory_db().as_std_path()).map_err(|e| failed(&e))?;
        snapshots = store::forget(db.conn(), input.snapshot.as_deref()).map_err(|e| failed(&e))?;
    }
    if let Some(name) = input.snapshot.as_deref()
        && snapshots == 0
    {
        return Err(Failure::blocked(
            "context.unknown_snapshot",
            format!("there is no snapshot `{name}`"),
        ));
    }
    Ok(Report::new(ForgetReport {
        snapshots,
        telemetry: 0,
    }))
}

impl WriteHuman for ForgetReport {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(
            w,
            "Deleted {} snapshots and {} telemetry records.",
            self.snapshots, self.telemetry
        )
    }
}
