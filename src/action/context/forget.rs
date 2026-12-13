//! `ivar context forget`: delete what the context module stores.

use std::io;

use serde::Serialize;

use crate::action::{Ctx, discover_hall};
use crate::error::{Failure, Outcome, Report, Warning, WriteHuman};
use crate::store::captures;
use crate::store::memory::context as store;
use crate::store::memory::db::MemoryDb;
use crate::store::memory::task_attempts;
use crate::store::memory::telemetry;

#[derive(Debug, Clone, Default)]
pub struct ForgetInput {
    /// Delete this snapshot.
    pub snapshot: Option<String>,
    /// Delete imported telemetry.
    pub telemetry: bool,
    /// Delete every capture session.
    pub captures: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ForgetReport {
    pub snapshots: usize,
    /// Imported sessions.
    pub telemetry: usize,
    /// Capture session directories fully deleted.
    pub captures: usize,
    /// Optimizer proposals, with their backups.
    pub proposals: usize,
    /// Whether the `ivar doctor --semantic` cache was there and is deleted.
    pub semantic_cache: bool,
}

/// With no flag, delete everything.
pub fn run(ctx: &Ctx, input: &ForgetInput) -> Outcome<ForgetReport> {
    let layout = discover_hall(ctx)?;
    let everything = input.snapshot.is_none() && !input.telemetry && !input.captures;
    let snapshots = everything || input.snapshot.is_some();
    let telemetry = everything || input.telemetry;
    let captures = everything || input.captures;
    let mut report = Report::new(ForgetReport::default());
    if snapshots || telemetry {
        match layout.memory_db().as_std_path().try_exists() {
            Ok(false) => {}
            Ok(true) => match MemoryDb::open(layout.memory_db().as_std_path()) {
                Ok(mut db) => forget_memory(&mut db, input, snapshots, telemetry, &mut report),
                Err(error) => report.warn(memory_warning("requested memory data", &error)),
            },
            Err(error) => report.warn(memory_warning("requested memory data", &error)),
        }
    }
    if captures {
        let deletion = captures::forget(&layout);
        report.value.captures = deletion.deleted;
        for (path, error) in deletion.errors {
            report.warn(Warning::new(
                "context.capture_delete_failed",
                path.display().to_string(),
                format!("could not fully delete captures: {error}"),
            ));
        }
    }
    // Captures and proposals before the cache: the cache's removal drops
    // `.ivar/context/` once it is empty.
    if everything {
        report.value.proposals = crate::store::context_proposals::forget(&layout)?;
        report.value.semantic_cache = crate::store::context_semantic::forget(&layout)?;
    }
    if let Some(name) = input.snapshot.as_deref()
        && report.value.snapshots == 0
        && report.is_clean()
    {
        let what = format!("there is no snapshot `{name}`");
        if !telemetry && !captures {
            return Err(Failure::blocked("context.unknown_snapshot", what));
        }
        report.warn(Warning::new("context.unknown_snapshot", name, what));
    }
    Ok(report)
}

fn forget_memory(
    db: &mut MemoryDb,
    input: &ForgetInput,
    snapshots: bool,
    sessions: bool,
    report: &mut Report<ForgetReport>,
) {
    if snapshots {
        // Keep attempts and their snapshots together if either deletion fails.
        let deleted = (|| {
            let tx = db.conn_mut().transaction()?;
            let snapshots = store::forget(&tx, input.snapshot.as_deref())?;
            let task = input
                .snapshot
                .as_deref()
                .map(|name| name.strip_prefix("agent:").unwrap_or(name));
            task_attempts::forget(&tx, task)?;
            tx.commit()?;
            Ok::<_, rusqlite::Error>(snapshots)
        })();
        match deleted {
            Ok(count) => report.value.snapshots = count,
            Err(error) => report.warn(memory_warning("snapshots and task attempts", &error)),
        }
    }
    if sessions {
        let deleted = (|| {
            let tx = db.conn_mut().transaction()?;
            let sessions = telemetry::forget(&tx)?;
            tx.commit()?;
            Ok::<_, rusqlite::Error>(sessions)
        })();
        match deleted {
            Ok(count) => report.value.telemetry = count,
            Err(error) => report.warn(memory_warning("telemetry", &error)),
        }
    }
}

fn memory_warning(subject: &str, error: &dyn std::fmt::Display) -> Warning {
    Warning::new(
        "context.snapshot_failed",
        subject,
        format!("could not delete {subject}: {error}"),
    )
}

impl WriteHuman for ForgetReport {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(
            w,
            "Deleted {} snapshots, telemetry for {} sessions, and {} capture session directories.",
            self.snapshots, self.telemetry, self.captures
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
