//! `ivar context bind`: tie a harness subagent to the task it was dispatched for.
//!
//! The `agent:<feature>/<task>` snapshot is saved before dispatch and cannot
//! hold the id the harness gives the subagent. Each bind appends one attempt to
//! the task: the first is the task's own, every later one a retry.

use std::io;

use serde::Serialize;

use crate::action::{Ctx, discover_hall};
use crate::domain::session::rfc3339_now;
use crate::error::{Failure, Outcome, Report, WriteHuman};
use crate::store::memory::db::MemoryDb;
use crate::store::memory::task_attempts;

/// The schema name of `--json`.
pub const SCHEMA: &str = "ivar.context.bind/1";

#[derive(Debug, Clone)]
pub struct BindInput {
    /// `<feature>/<task>`, the key of the task's `agent:` snapshot.
    pub task: String,
    /// The id the harness gave the subagent.
    pub agent_id: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct BindReport {
    pub schema: &'static str,
    pub task: String,
    pub agent_id: String,
    /// From 1.
    pub attempt: u64,
    /// True from the second attempt on.
    pub retry: bool,
}

/// Whether `task` reads `<feature>/<task>`.
pub(crate) fn valid_task(task: &str) -> bool {
    task.split_once('/').is_some_and(|(feature, name)| {
        !feature.is_empty()
            && !name.is_empty()
            && !name.contains('/')
            && !task.contains(char::is_whitespace)
    })
}

pub fn run(ctx: &Ctx, input: &BindInput) -> Outcome<BindReport> {
    let task = input.task.strip_prefix("agent:").unwrap_or(&input.task);
    if !valid_task(task) {
        return Err(Failure::blocked(
            "context.invalid_task",
            "a task is named `<feature>/<task>`",
        ));
    }
    // An id is a file name in the harness logs: anything else is no agent.
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if input.agent_id.is_empty() || !input.agent_id.chars().all(plain) {
        return Err(Failure::blocked(
            "context.invalid_agent_id",
            "an agent id is letters, digits, `-` and `_`",
        ));
    }
    let layout = discover_hall(ctx)?;
    let failed = |e: &dyn std::fmt::Display| Failure::failed("context.bind_failed", e.to_string());
    let mut db = MemoryDb::open(layout.memory_db().as_std_path()).map_err(|e| failed(&e))?;
    let attempt = task_attempts::bind(db.conn_mut(), task, &input.agent_id, &rfc3339_now())
        .map_err(|e| match e {
            task_attempts::BindError::TaskTaken(_) => {
                Failure::blocked("context.agent_already_bound", e.to_string())
            }
            task_attempts::BindError::Sqlite(_) => failed(&e),
        })?;
    Ok(Report::new(BindReport {
        schema: SCHEMA,
        task: task.to_owned(),
        agent_id: input.agent_id.clone(),
        attempt,
        retry: attempt > 1,
    }))
}

impl WriteHuman for BindReport {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        let kind = if self.retry { "retry" } else { "first attempt" };
        writeln!(
            w,
            "Bound agent {} to {} (attempt {}, {kind}).",
            self.agent_id, self.task, self.attempt
        )
    }
}
