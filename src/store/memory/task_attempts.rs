//! Which harness subagents ran a task: ids only (ADR 0014).

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

/// One dispatch of a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    /// `<feature>/<task>`.
    pub task: String,
    /// From 1. The first is the task's own agent; later ones are retries.
    pub attempt: u64,
    pub agent_id: String,
}

/// Append `agent_id` to the attempts of `task` and return its attempt number.
/// Binding the same id again keeps its number.
///
/// # Errors
///
/// [`BindError::TaskTaken`] when `agent_id` is already bound to another task,
/// and [`BindError::Sqlite`] when `SQLite` fails.
pub fn bind(conn: &mut Connection, task: &str, agent_id: &str, at: &str) -> Result<u64, BindError> {
    let tx = Transaction::new(conn, TransactionBehavior::Immediate)?;
    let other: Option<String> = tx
        .query_row(
            "SELECT task FROM context_task_attempts WHERE agent_id = ?1 AND task <> ?2 LIMIT 1",
            [agent_id, task],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(other) = other {
        return Err(BindError::TaskTaken(other));
    }
    let known: Option<u64> = tx
        .query_row(
            "SELECT attempt FROM context_task_attempts WHERE task = ?1 AND agent_id = ?2",
            [task, agent_id],
            |row| row.get(0),
        )
        .optional()?;
    let attempt = match known {
        Some(attempt) => attempt,
        None => {
            let next: u64 = tx.query_row(
                "SELECT COALESCE(MAX(attempt), 0) + 1 FROM context_task_attempts WHERE task = ?1",
                [task],
                |row| row.get(0),
            )?;
            tx.execute(
                "INSERT INTO context_task_attempts (task, attempt, agent_id, bound_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![task, next, agent_id, at],
            )?;
            next
        }
    };
    tx.commit()?;
    Ok(attempt)
}

/// Why an agent could not be bound.
#[derive(Debug, thiserror::Error)]
pub enum BindError {
    #[error("agent is already bound to {0}: an agent runs one task")]
    TaskTaken(String),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

/// Every attempt, by task and attempt number.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn all(conn: &Connection) -> rusqlite::Result<Vec<Attempt>> {
    let mut stmt = conn.prepare(
        "SELECT task, attempt, agent_id FROM context_task_attempts ORDER BY task, attempt",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(Attempt {
            task: row.get(0)?,
            attempt: row.get(1)?,
            agent_id: row.get(2)?,
        })
    })?;
    rows.collect()
}

/// The attempts of the tasks of `feature` (`<feature>/<task>`), by task and
/// attempt number, read with an index range rather than a full scan.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn for_feature(conn: &Connection, feature: &str) -> rusqlite::Result<Vec<Attempt>> {
    // `0` is the character after `/`, so this range is every `<feature>/…`.
    let mut stmt = conn.prepare(
        "SELECT task, attempt, agent_id FROM context_task_attempts
         WHERE task >= ?1 AND task < ?2 ORDER BY task, attempt",
    )?;
    let rows = stmt.query_map([format!("{feature}/"), format!("{feature}0")], |row| {
        Ok(Attempt {
            task: row.get(0)?,
            attempt: row.get(1)?,
            agent_id: row.get(2)?,
        })
    })?;
    rows.collect()
}

/// Delete the attempts of `task`, or every attempt.
///
/// # Errors
///
/// When `SQLite` fails.
pub fn forget(conn: &Connection, task: Option<&str>) -> rusqlite::Result<usize> {
    match task {
        Some(task) => conn.execute("DELETE FROM context_task_attempts WHERE task = ?1", [task]),
        None => conn.execute("DELETE FROM context_task_attempts", []),
    }
}
