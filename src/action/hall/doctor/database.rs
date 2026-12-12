//! The two hall databases: `graph.db` (derived) and `memory.db` (primary).
//!
//! Read-only except for one write: a legacy `memory.db` that is really the
//! graph is moved to `graph.db` here, because a doctor that waited for
//! another command would report the legacy file as corrupt.

use std::path::Path;

use camino::Utf8Path;

use crate::action::graph::mcp_registration::runs_graph_mcp;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::memory::db::{MemoryDb, MemoryDbError, open_for_reading};
use crate::store::memory::schema::{FTS_TABLES, MEMORY_SCHEMA_VERSION};
use crate::store::memory::split::{SplitError, ensure_split, probe_legacy_graph_db};

use crate::domain::finding::Finding;

pub(super) fn database_diagnoses(layout: &Layout, manifest: &Manifest) -> Vec<Finding> {
    let graph_db = layout.graph_db();
    let memory_db = layout.memory_db();

    if !graph_db.exists()
        && memory_db.exists()
        && !matches!(probe_legacy_graph_db(memory_db.as_std_path()), Ok(false))
    {
        return match ensure_split(layout) {
            Ok(()) => Vec::new(),
            Err(SplitError::Busy) => vec![Finding::new(
                "memory.split_busy",
                memory_db.to_string(),
                format!(
                    "`{memory_db}` still holds the graph and another process has it open, \
                     so it was not moved to `graph.db`"
                ),
                "Stop sessions and MCP servers started by an older `ivar`, \
                 then run `ivar doctor` again."
                    .to_owned(),
            )],
            Err(error) => vec![Finding::new(
                "memory.split_failed",
                memory_db.to_string(),
                format!("could not move the legacy graph `{memory_db}` to `graph.db`: {error}"),
                "Check that `.ivar/` is writable and has free space, \
                 then run `ivar doctor` again."
                    .to_owned(),
            )],
        };
    }

    let mut findings = Vec::new();
    if !graph_db.exists() && manifest.mcp_servers().iter().any(runs_graph_mcp) {
        findings.push(Finding::new(
            "graph.db_missing",
            graph_db.to_string(),
            format!("the graph MCP server is registered but `{graph_db}` does not exist"),
            "Run `ivar graph index` to rebuild it.".to_owned(),
        ));
    }
    if memory_db.exists() {
        findings.extend(memory_db_diagnosis(&memory_db));
    } else if graph_db.exists() {
        findings.push(Finding::new(
            "memory.db_missing",
            memory_db.to_string(),
            format!("`{memory_db}` does not exist next to `{graph_db}`"),
            "Run `ivar memory status` to create it.".to_owned(),
        ));
    }
    findings
}

fn memory_db_diagnosis(path: &Utf8Path) -> Option<Finding> {
    let corrupt = |reason: String| {
        Finding::new(
            "memory.db_corrupt",
            path.to_string(),
            format!("`{path}` is not a usable memory database: {reason}"),
            "Run `ivar memory clean`, which deletes every observation, then \
             `ivar memory status` to create it afresh."
                .to_owned(),
        )
    };
    let not_checked = |reason: String| {
        Finding::new(
            "memory.db_not_checked",
            path.to_string(),
            format!("`{path}` could not be read to check it: {reason}"),
            "Run `ivar doctor` where `.ivar/` is writable, or `ivar memory status` there \
             to fold the write-ahead log into the database."
                .to_owned(),
        )
    };
    let inspection = match MemoryDb::inspect(path.as_std_path()) {
        Ok(inspection) => inspection,
        Err(MemoryDbError::Sqlite(error)) if is_unreadable_here(&error) => {
            return Some(not_checked(error.to_string()));
        }
        Err(error) => return Some(corrupt(error.to_string())),
    };
    match quick_check(path.as_std_path()) {
        Ok(rows) => match classify_quick_check(&rows) {
            Verdict::Ok => {}
            Verdict::Fts(tables) => {
                let names = tables.join("`, `");
                return Some(Finding::new(
                    "memory.fts_corrupt",
                    path.to_string(),
                    format!("the full-text index of `{names}` in `{path}` is damaged"),
                    "Run `ivar memory repair`, then `ivar doctor` again.".to_owned(),
                ));
            }
            Verdict::Corrupt => return Some(corrupt(rows.join("; "))),
        },
        Err(error) if is_unreadable_here(&error) => return Some(not_checked(error.to_string())),
        Err(error) => return Some(corrupt(error.to_string())),
    }
    if inspection.schema_version > MEMORY_SCHEMA_VERSION {
        return Some(Finding::new(
            "memory.schema_newer",
            path.to_string(),
            format!(
                "memory schema is version {}, this ivar knows up to {MEMORY_SCHEMA_VERSION}",
                inspection.schema_version
            ),
            "Run `ivar upgrade` to a build that knows this schema.".to_owned(),
        ));
    }
    if inspection.polluted {
        return Some(Finding::new(
            "memory.db_polluted",
            path.to_string(),
            format!("an older `ivar` created graph tables inside `{path}`"),
            "Stop every process of an older `ivar`, then run `ivar memory status` \
             with this build to repair it."
                .to_owned(),
        ));
    }
    None
}

/// `SQLite` answers `READONLY` or `CANTOPEN`, never a corruption code, when a
/// WAL database cannot get its `-shm` file in a directory it cannot write: the
/// file is unread, not damaged.
fn is_unreadable_here(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(rusqlite::ErrorCode::ReadOnly | rusqlite::ErrorCode::CannotOpen)
    )
}

// Only memory.db gets a full quick_check: it is small and primary, while
// graph.db can be hundreds of MB and is rebuilt by `ivar graph index`.
fn quick_check(path: &Path) -> rusqlite::Result<Vec<String>> {
    let conn = open_for_reading(path)?;
    let mut stmt = conn.prepare("PRAGMA quick_check")?;
    stmt.query_map([], |row| row.get(0))?.collect()
}

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Ok,
    /// Every row is a damaged FTS5 index of the schema: `ivar memory repair` fixes it.
    Fts(Vec<&'static str>),
    Corrupt,
}

/// Assumes `SQLite` words an FTS5 index fault in `PRAGMA quick_check` as
/// `malformed inverted index for FTS5 table main.<table>`. Any other wording
/// classifies as `Corrupt`, the safe direction (`memory.db_corrupt`).
/// `quick_check` always returns at least one row, so an empty set is treated
/// as sound rather than damaged.
fn classify_quick_check(rows: &[String]) -> Verdict {
    if rows.is_empty() || rows == ["ok"] {
        return Verdict::Ok;
    }
    let mut tables = Vec::new();
    for row in rows {
        let named = row
            .strip_prefix("malformed inverted index for FTS5 table main.")
            .and_then(|table| FTS_TABLES.iter().find(|known| **known == table));
        match named {
            Some(table) => {
                if !tables.contains(table) {
                    tables.push(*table);
                }
            }
            None => return Verdict::Corrupt,
        }
    }
    Verdict::Fts(tables)
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/hall/doctor/database.rs"]
mod tests;
