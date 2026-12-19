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
use crate::store::memory::db::{
    MemoryDb, MemoryDbError, MemoryInspection, open_for_reading, open_read_only,
};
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
    diagnose_result(path, initial_check(path.as_std_path()))
}

fn diagnose_result(path: &Utf8Path, initial: Check) -> Option<Finding> {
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
            "Check access to `.ivar/`, then run `ivar doctor` again when the database is available."
                .to_owned(),
        )
    };
    let result = match initial {
        Check::Corrupt(_) => confirm_check(path.as_std_path()),
        other => other,
    };
    let inspection = match result {
        Check::Healthy(inspection) => inspection,
        Check::NotChecked(reason) => return Some(not_checked(reason)),
        Check::Corrupt(reason) => return Some(corrupt(reason)),
        Check::Fts(tables) => {
            let names = tables.join("`, `");
            return Some(Finding::new(
                "memory.fts_corrupt",
                path.to_string(),
                format!("the full-text index of `{names}` in `{path}` is damaged"),
                "Run `ivar memory repair`, then `ivar doctor` again.".to_owned(),
            ));
        }
    };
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

#[derive(Debug)]
enum Check {
    Healthy(MemoryInspection),
    Fts(Vec<&'static str>),
    Corrupt(String),
    NotChecked(String),
}

fn classify_error(error: &MemoryDbError) -> Check {
    match error {
        MemoryDbError::ForeignApplication { .. } => Check::Corrupt(error.to_string()),
        MemoryDbError::Sqlite(sqlite)
            if matches!(
                sqlite.sqlite_error_code(),
                Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
            ) =>
        {
            Check::Corrupt(error.to_string())
        }
        _ => Check::NotChecked(error.to_string()),
    }
}

// Inspection runs fixed queries against the expected schema. A query error or
// an unexpected value type can therefore indicate schema damage, but must be
// confirmed using a normal read before recommending deletion.
fn classify_inspection_error(error: &MemoryDbError) -> Check {
    match error {
        MemoryDbError::Sqlite(rusqlite::Error::InvalidColumnType(..)) => {
            Check::Corrupt(error.to_string())
        }
        MemoryDbError::Sqlite(
            rusqlite::Error::SqliteFailure(sqlite, _)
            | rusqlite::Error::SqlInputError { error: sqlite, .. },
        ) if sqlite.extended_code & 0xff == rusqlite::ffi::SQLITE_ERROR => {
            Check::Corrupt(error.to_string())
        }
        _ => classify_error(error),
    }
}

fn check_rows(inspection: MemoryInspection, rows: &[String]) -> Check {
    match classify_quick_check(rows) {
        Verdict::Ok => Check::Healthy(inspection),
        Verdict::Fts(tables) => Check::Fts(tables),
        Verdict::Corrupt => Check::Corrupt(rows.join("; ")),
    }
}

fn initial_check(path: &Path) -> Check {
    let inspection = match MemoryDb::inspect(path) {
        Ok(inspection) => inspection,
        Err(error) => return classify_inspection_error(&error),
    };
    let rows = open_for_reading(path).and_then(|conn| quick_check(&conn));
    match rows {
        Ok(rows) => check_rows(inspection, &rows),
        Err(error) => classify_error(&error.into()),
    }
}

fn confirm_check(path: &Path) -> Check {
    let mut conn = match open_read_only(path) {
        Ok(conn) => conn,
        Err(error) => return classify_error(&error.into()),
    };
    let tx = match conn.transaction() {
        Ok(tx) => tx,
        Err(error) => return classify_error(&error.into()),
    };
    let inspection = match MemoryDb::inspect_connection(&tx) {
        Ok(inspection) => inspection,
        Err(error) => return classify_inspection_error(&error),
    };
    match quick_check(&tx) {
        Ok(rows) => check_rows(inspection, &rows),
        Err(error) => classify_error(&error.into()),
    }
}

// Only memory.db gets a full quick_check: it is small and primary, while
// graph.db can be hundreds of MB and is rebuilt by `ivar graph index`.
fn quick_check(conn: &rusqlite::Connection) -> rusqlite::Result<Vec<String>> {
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
