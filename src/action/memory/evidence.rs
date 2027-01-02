//! Read bounded evidence from persisted hall observations.

use std::io;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

use serde::Serialize;

use crate::action::{Ctx, discover_hall};
use crate::domain::session::{epoch_secs_from_rfc3339, rfc3339_from_epoch_secs, rfc3339_now};
use crate::error::{Failure, Outcome, Report, WriteHuman};
use crate::infra::hash;
use crate::store::memory::db::{
    MemoryDbError, ReadOnlyOpen, open_current_immutable, open_current_read_only_locked,
};
use crate::store::memory::observations::{EvidenceSelection, EvidenceSession, evidence_snapshot};
use crate::store::memory::retention::{SESSION_RETENTION_DAYS, cutoff_before};

use super::consolidate::attribute::IDLE_SECS;

pub(crate) const AMBIGUOUS: &str = "memory.evidence_ambiguous";
const MISSING: &str = "memory.evidence_missing";
const UNREADABLE: &str = "memory.evidence_unreadable";
const INCOMPATIBLE: &str = "memory.evidence_incompatible";

#[derive(Debug, Serialize)]
pub struct EvidenceReport {
    schema: &'static str,
    status: &'static str,
    snapshot_id: Option<String>,
    sessions: Vec<EvidenceSession>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
}

impl EvidenceReport {
    fn without_evidence(reason: Option<&'static str>) -> Self {
        Self {
            schema: "ivar.memory.evidence/1",
            status: if reason.is_some() {
                "unavailable"
            } else {
                "empty"
            },
            snapshot_id: None,
            sessions: Vec::new(),
            reason,
        }
    }
}

/// Read already committed evidence from the hall discovered at the working directory.
///
/// # Errors
///
/// When no hall is found or a requested session matches multiple conversations.
pub fn run(ctx: &Ctx, session: Option<&str>) -> Outcome<EvidenceReport> {
    let layout = discover_hall(ctx)?;
    read_at(layout.memory_db().as_std_path(), session, &rfc3339_now())
}

fn read_at(path: &Path, session: Option<&str>, now: &str) -> Outcome<EvidenceReport> {
    let unavailable = |reason| Ok(Report::new(EvidenceReport::without_evidence(Some(reason))));
    let metadata = match std::fs::metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return unavailable(MISSING),
        Ok(metadata) if metadata.is_file() && metadata.len() > 0 => metadata,
        _ => return unavailable(UNREADABLE),
    };
    // Avoid rebuilding the shared-memory index for an orphaned WAL.
    // SQLite locking protects the snapshot even if a writer starts after this check.
    if !wal_sidecars_ready(path).unwrap_or(false) {
        return unavailable(UNREADABLE);
    }
    let mut opened = open_current_read_only_locked(path);
    // In a read-only host sandbox, SQLite cannot create sidecars for a
    // checkpointed WAL database. Keep locking for live databases and preserve
    // lock failures. Only try the immutable reader when sidecars are absent.
    let immutable = matches!(
        &opened,
        Err(MemoryDbError::Sqlite(rusqlite::Error::SqliteFailure(error, _)))
            if matches!(error.code, rusqlite::ErrorCode::CannotOpen | rusqlite::ErrorCode::ReadOnly)
    ) && sidecars_absent(path);
    if immutable {
        opened = open_current_immutable(path);
    }
    let conn = match opened {
        Ok(ReadOnlyOpen::Current(conn)) => conn,
        Ok(ReadOnlyOpen::Outdated { .. })
        | Err(MemoryDbError::NewerSchema { .. } | MemoryDbError::ForeignApplication { .. }) => {
            return unavailable(INCOMPATIBLE);
        }
        Err(MemoryDbError::Sqlite(_)) => return unavailable(UNREADABLE),
    };

    let now_secs = epoch_secs_from_rfc3339(now).unwrap_or_default();
    let cutoff = cutoff_before(
        u64::try_from(now_secs).unwrap_or_default(),
        SESSION_RETENTION_DAYS,
    );
    // Consolidation compares whole seconds. Include all fractions of the
    // second that is exactly 30 minutes before the snapshot.
    let idle_before = rfc3339_from_epoch_secs((now_secs - IDLE_SECS + 1) as f64);
    let selection = evidence_snapshot(&conn, session, &cutoff, now, &idle_before);
    // Discard the unlocked read if a writer started or checkpointed meanwhile.
    if immutable
        && !(sidecars_absent(path)
            && std::fs::metadata(path).is_ok_and(|after| {
                (after.dev(), after.ino(), after.ctime(), after.ctime_nsec())
                    == (
                        metadata.dev(),
                        metadata.ino(),
                        metadata.ctime(),
                        metadata.ctime_nsec(),
                    )
            }))
    {
        return unavailable(UNREADABLE);
    }
    let sessions = match selection {
        Ok(EvidenceSelection::Sessions(sessions)) => sessions,
        Ok(EvidenceSelection::Ambiguous) => {
            return Err(Failure::failed(
                AMBIGUOUS,
                "session matches multiple conversations",
            ));
        }
        Err(_) => return unavailable(UNREADABLE),
    };
    if sessions.is_empty() {
        return Ok(Report::new(EvidenceReport::without_evidence(None)));
    }

    let identity: Vec<_> = sessions
        .iter()
        .map(|session| {
            let events: Vec<_> = session
                .events
                .iter()
                .map(|event| event.event_id.as_str())
                .collect();
            (&session.provider, &session.native_session_id, events)
        })
        .collect();
    let bytes = serde_json::to_vec(&identity)
        .map_err(|error| Failure::failed("cli.render_failed", error.to_string()))?;
    Ok(Report::new(EvidenceReport {
        schema: "ivar.memory.evidence/1",
        status: "ok",
        snapshot_id: Some(hash::bytes(&bytes)),
        sessions,
        reason: None,
    }))
}

fn sidecar(path: &Path, suffix: &str) -> std::ffi::OsString {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name
}

fn sidecars_absent(path: &Path) -> bool {
    ["-wal", "-shm", "-journal"].into_iter().all(|suffix| {
        std::fs::symlink_metadata(sidecar(path, suffix))
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
    })
}

fn wal_sidecars_ready(path: &Path) -> io::Result<bool> {
    let shm = Path::new(&sidecar(path, "-shm")).try_exists()?;
    match std::fs::metadata(sidecar(path, "-wal")) {
        Ok(wal) => Ok(shm || wal.len() == 0),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(!shm),
        Err(error) => Err(error),
    }
}

impl WriteHuman for EvidenceReport {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(w, "Memory evidence ({})", self.status)?;
        if let Some(reason) = self.reason {
            writeln!(w, "  {reason}")?;
        }
        if let Some(id) = &self.snapshot_id {
            writeln!(w, "  Snapshot {id}")?;
        }
        for session in &self.sessions {
            let truncated = if session.truncated {
                " (more events omitted)"
            } else {
                ""
            };
            writeln!(
                w,
                "  {:?} / {:?} (session {:?}){truncated}",
                session.provider, session.native_session_id, session.session_id
            )?;
            for event in &session.events {
                writeln!(
                    w,
                    "    {:?} {:?} {:?}",
                    event.event_id, event.occurred_at, event.source_event
                )?;
                writeln!(w, "      {:?}", event.body)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/memory/evidence.rs"]
mod tests;
