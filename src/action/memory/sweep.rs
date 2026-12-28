//! Deletes `session.*` observations whose session ended more than the
//! retention window ago, request fingerprints older than 90 days, expires overdue handoffs and messages and prunes
//! their terminal rows, and maintains the automation decisions. Runs under a non-waiting `memory.lock` held for the
//! whole sweep and never creates `memory.db`.

use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use camino::Utf8Path;

use crate::action::automation::sweep::{DecisionsSwept, sweep_decisions};
use crate::action::memory::consolidate;
use crate::action::memory::events::{MemoryEventScope, report_memory_event};
use crate::action::memory::page_file::SESSION_PAGES_DIR;
use crate::action::memory::reindex;
use crate::domain::coordination::TERMINAL_RETENTION_DAYS;
use crate::domain::observation::SourceEvent;
use crate::domain::session::{epoch_secs_from_rfc3339, rfc3339_now};
use crate::error::Failure;
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::memory::context::SNAPSHOT_RETENTION_DAYS;
use crate::store::memory::coordination;
use crate::store::memory::db::MemoryDb;
use crate::store::memory::page_source::parse_page;
use crate::store::memory::retention::{
    FINGERPRINT_RETENTION_DAYS, SESSION_RETENTION_DAYS, cutoff_before, cutoff_day_before,
    delete_expired_fingerprints, delete_expired_sessions,
};
use crate::store::memory::telemetry::TELEMETRY_RETENTION_DAYS;
use crate::store::memory::usage::{self, USAGE_RETENTION_DAYS};

/// Rows deleted per statement. A test build uses two, so a backlog that spans
/// batches stays a handful of rows.
const BATCH: usize = if cfg!(test) { 2 } else { 1000 };
const STATE_FILE: &str = "_sweep.json";
/// The sweep compacts `memory.db` once at least one page in this many is free,
const COMPACT_FREE_SHARE: i64 = 4;
/// and the free pages hold at least this many bytes.
const COMPACT_FREE_BYTES: i64 = if cfg!(test) {
    256 * 1024
} else {
    32 * 1024 * 1024
};

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SweepState {
    pub last_sweep_at: Option<String>,
    pub last_error: Option<String>,
    pub swept_total: u64,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SweepReport {
    pub deleted: usize,
    pub pages_removed: usize,
    pub usage_pruned: usize,
    pub fingerprints_pruned: usize,
    /// Declined decisions nothing matches any more and deferrals past their date.
    pub decisions_expired: usize,
    /// Decisions that took the texts of the groups that now match them.
    pub decisions_extended: usize,
    pub handoffs_expired: usize,
    pub messages_expired: usize,
    pub coordination_pruned: usize,
    pub busy: bool,
}

#[derive(Debug, Default)]
struct CoordinationSwept {
    handoffs_expired: usize,
    messages_expired: usize,
    pruned: usize,
}

/// Sweeps expired sessions, or reports `busy` instead of waiting when another
/// process holds `memory.lock`. The lock is held for the whole sweep.
///
/// # Errors
///
/// When the lock or the database cannot be used; the error is recorded in
/// `_sweep.json`.
pub fn sweep(layout: &Layout, now_epoch_secs: u64) -> Result<SweepReport, Failure> {
    let mut state = read_state(layout);
    // Held across every batch: releasing between batches lets a sibling
    // process holding a duplicate of the closed fd make the next attempt busy.
    let _lock = match fs::try_lock_exclusive(&layout.memory_lock()) {
        Ok(Some(lock)) => lock,
        Ok(None) => {
            return Ok(SweepReport {
                busy: true,
                ..SweepReport::default()
            });
        }
        Err(error) => return Err(record_failure(layout, &mut state, error.to_string())),
    };
    let cutoff = cutoff_before(now_epoch_secs, SESSION_RETENTION_DAYS);
    let Expired {
        deleted,
        usage_pruned,
        fingerprints_pruned,
        decisions,
    } = delete_all_expired(layout, &cutoff, now_epoch_secs)
        .map_err(|error| record_failure(layout, &mut state, error))?;
    let pages_removed = expire_session_pages(layout, now_epoch_secs)
        .map_err(|error| record_failure(layout, &mut state, error))?;
    let coordination = expire_coordination(layout, now_epoch_secs)
        .map_err(|error| record_failure(layout, &mut state, error))?;
    state.swept_total += u64::try_from(deleted).unwrap_or(u64::MAX);
    state.last_sweep_at = Some(rfc3339_now());
    state.last_error = None;
    let _ = write_state(layout, &state);
    Ok(SweepReport {
        deleted,
        pages_removed,
        usage_pruned,
        fingerprints_pruned,
        decisions_expired: decisions.expired,
        decisions_extended: decisions.extended,
        handoffs_expired: coordination.handoffs_expired,
        messages_expired: coordination.messages_expired,
        coordination_pruned: coordination.pruned,
        busy: false,
    })
}

fn record_failure(layout: &Layout, state: &mut SweepState, error: String) -> Failure {
    state.last_error = Some(error.clone());
    let _ = write_state(layout, state);
    Failure::failed("memory.sweep_failed", error)
}

/// # Errors
///
/// As [`sweep`].
pub fn sweep_now(layout: &Layout) -> Result<SweepReport, Failure> {
    let secs = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    sweep(layout, secs)
}

#[must_use]
pub fn read_state(layout: &Layout) -> SweepState {
    std::fs::read_to_string(layout.memory_spool_dir().join(STATE_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_state(layout: &Layout, state: &SweepState) -> Result<(), Box<dyn std::error::Error>> {
    let dir = layout.memory_spool_dir();
    std::fs::create_dir_all(&dir)?;
    fs::write_atomic(&dir.join(STATE_FILE), &serde_json::to_vec_pretty(state)?)?;
    Ok(())
}

#[derive(Debug, Default)]
struct Expired {
    deleted: usize,
    usage_pruned: usize,
    fingerprints_pruned: usize,
    decisions: DecisionsSwept,
}

fn delete_all_expired(
    layout: &Layout,
    cutoff: &str,
    now_epoch_secs: u64,
) -> Result<Expired, String> {
    if !layout.memory_db().exists() {
        return Ok(Expired::default());
    }
    let mut db = MemoryDb::open(layout.memory_db().as_std_path()).map_err(|e| e.to_string())?;
    let mut total = 0;
    loop {
        let deleted = delete_expired_sessions(&mut db, cutoff, BATCH).map_err(|e| e.to_string())?;
        total += deleted;
        if deleted < BATCH {
            break;
        }
    }
    let usage_cutoff =
        i64::try_from(now_epoch_secs.saturating_sub(USAGE_RETENTION_DAYS * 86_400)).unwrap_or(0);
    let usage_pruned = usage::prune(db.conn(), usage_cutoff).map_err(|e| e.to_string())?;
    let fingerprints_pruned = delete_expired_fingerprints(
        &db,
        &cutoff_day_before(now_epoch_secs, FINGERPRINT_RETENTION_DAYS),
    )
    .map_err(|e| e.to_string())?;
    let decisions = sweep_decisions(&mut db, now_epoch_secs).map_err(|e| e.to_string())?;
    crate::store::memory::context::prune(
        db.conn(),
        &cutoff_before(now_epoch_secs, SNAPSHOT_RETENTION_DAYS),
    )
    .map_err(|e| e.to_string())?;
    crate::store::memory::telemetry::prune(
        db.conn(),
        &cutoff_before(now_epoch_secs, TELEMETRY_RETENTION_DAYS),
    )
    .map_err(|e| e.to_string())?;
    // A failed compaction (full disk, busy database) leaves the file as it was
    // and is not reported: the next sweep tries again.
    let compacted = needs_compaction(db.conn()).map_err(|e| e.to_string())?
        && db.conn().execute_batch("VACUUM").is_ok();
    if total > 0 || fingerprints_pruned > 0 || compacted {
        let checkpoint = db
            .conn()
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        // After a compaction, a full disk can fail here too.
        if !compacted {
            checkpoint.map_err(|e| e.to_string())?;
        }
    }
    Ok(Expired {
        deleted: total,
        usage_pruned,
        fingerprints_pruned,
        decisions,
    })
}

fn needs_compaction(conn: &rusqlite::Connection) -> rusqlite::Result<bool> {
    let pragma =
        |name: &str| conn.query_row(&format!("PRAGMA {name}"), [], |row| row.get::<_, i64>(0));
    let free = pragma("freelist_count")?;
    Ok(free * COMPACT_FREE_SHARE >= pragma("page_count")?
        && free * pragma("page_size")? >= COMPACT_FREE_BYTES)
}

fn expire_coordination(layout: &Layout, now_epoch_secs: u64) -> Result<CoordinationSwept, String> {
    if !layout.memory_db().exists() {
        return Ok(CoordinationSwept::default());
    }
    let db = MemoryDb::open(layout.memory_db().as_std_path()).map_err(|e| e.to_string())?;
    let now = i64::try_from(now_epoch_secs).unwrap_or(i64::MAX);
    let expired = coordination::expire_overdue(db.conn(), now).map_err(|e| e.to_string())?;
    for id in &expired.handoffs {
        report_memory_event(
            layout,
            &MemoryEventScope::default(),
            SourceEvent::HandoffExpired,
            &serde_json::json!({ "id": id }),
        );
    }
    let pruned = coordination::prune_terminal(
        db.conn(),
        now.saturating_sub(TERMINAL_RETENTION_DAYS * 86_400),
    )
    .map_err(|e| e.to_string())?;
    Ok(CoordinationSwept {
        handoffs_expired: expired.handoffs.len(),
        messages_expired: expired.messages,
        pruned,
    })
}

/// A page ages from its conversation's marker in `_consolidate.json`, keyed by
/// the file stem, or from its mtime when the marker is gone. A page whose
/// frontmatter does not parse is left to lint and doctor.
fn expire_session_pages(layout: &Layout, now_epoch_secs: u64) -> Result<usize, String> {
    let dir = layout.root().join(SESSION_PAGES_DIR);
    let Ok(entries) = dir.read_dir_utf8() else {
        return Ok(0);
    };
    let state = consolidate::state::read_state(layout);
    let now = i64::try_from(now_epoch_secs).unwrap_or(i64::MAX);
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension() != Some("md") {
            continue;
        }
        let Some(name) = path.file_stem().map(str::to_owned) else {
            continue;
        };
        let rel = format!("{SESSION_PAGES_DIR}{name}.md");
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let Ok(page) = parse_page(&rel, &text) else {
            continue;
        };
        let last_at = state
            .markers
            .get(&name)
            .and_then(|marker| epoch_secs_from_rfc3339(&marker.last_at))
            .or_else(|| mtime_epoch(path))
            .unwrap_or(now);
        if consolidate::is_expired(&page.meta, last_at, now) {
            std::fs::remove_file(path).map_err(|e| e.to_string())?;
            // The marker stays so consolidation does not recreate the page
            // without its expires_at; consolidation prunes it after PAGE_TTL_DAYS.
            removed += 1;
        }
    }
    if removed > 0 && layout.memory_db().exists() {
        let mut db = MemoryDb::open(layout.memory_db().as_std_path()).map_err(|e| e.to_string())?;
        reindex::refresh_locked(layout, &mut db, false).map_err(|f| f.what)?;
    }
    Ok(removed)
}

fn mtime_epoch(path: &Utf8Path) -> Option<i64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    i64::try_from(
        modified
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()?
            .as_secs(),
    )
    .ok()
}

#[cfg(test)]
#[path = "../../../tests/unit/action/memory/sweep.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/action/memory/sweep_pages.rs"]
mod pages_tests;

#[cfg(test)]
#[path = "../../../tests/unit/action/memory/sweep_queues.rs"]
mod queues_tests;

#[cfg(test)]
#[path = "../../../tests/unit/action/memory/sweep_decisions.rs"]
mod decisions_tests;
