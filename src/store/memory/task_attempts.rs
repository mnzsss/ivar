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
/// When `SQLite` fails.
pub fn bind(conn: &mut Connection, task: &str, agent_id: &str, at: &str) -> rusqlite::Result<u64> {
    let tx = Transaction::new(conn, TransactionBehavior::Immediate)?;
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
