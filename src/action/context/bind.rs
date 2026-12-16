//! `ivar context bind`: tie a harness subagent to the task it was dispatched for.
//!
//! The `agent:<feature>/<task>` snapshot is saved before dispatch and cannot
//! hold the id the harness gives the subagent. Each bind appends one attempt to
//! the task: the first is the task's own, every later one a retry.

use std::io;
use std::time::Duration;

use serde::Serialize;

use crate::action::{Ctx, discover_hall};
use crate::domain::session::rfc3339_now;
use crate::error::{Failure, Outcome, Report, WriteHuman};
use crate::store::memory::db::{MemoryDb, ReadOnlyOpen, open_current_read_only};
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

/// The task a dispatch prompt names: its first word is `agent:<feature>/<task>`.
/// The word is taken whole, so trailing punctuation (`agent:feat/t1,`) makes
/// the task invalid and the dispatch is ignored without a diagnostic: leave a
/// space after the marker.
pub(crate) fn marker_task(prompt: &str) -> Option<&str> {
    let task = prompt.split_whitespace().next()?.strip_prefix("agent:")?;
    valid_task(task).then_some(task)
}

/// Whether `id` can be an agent id: it is a file name in the harness logs.
fn valid_agent_id(id: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    !id.is_empty() && id.chars().all(plain)
}

/// Bind the subagent a `PostToolUse` hook saw dispatched: the task comes from
/// the marker that opens the prompt and the id from `agentId` in the tool
/// response. Binding again keeps the attempt, so a manual `ivar context bind`
/// of the same id adds nothing. A payload without marker or id is ignored.
pub(crate) fn bind_dispatch(
    layout: &crate::store::layout::Layout,
    tool_input: &serde_json::Value,
    tool_response: Option<&str>,
) -> Option<()> {
    let task = marker_task(tool_input.get("prompt")?.as_str()?)?;
    let response: serde_json::Value = serde_json::from_str(tool_response?).ok()?;
    let agent_id = response
        .get("agentId")?
        .as_str()
        .filter(|id| valid_agent_id(id))?;
    // A hook never migrates and never waits long: a file that is not at the
    // current schema is left to the next `ivar` command, and a busy one is
    // skipped after a short wait.
    let path = layout.memory_db();
    matches!(
        open_current_read_only(path.as_std_path()),
        Ok(ReadOnlyOpen::Current(_))
    )
    .then_some(())?;
    let mut db = MemoryDb::open_waiting(path.as_std_path(), Duration::from_millis(250)).ok()?;
    task_attempts::bind(db.conn_mut(), task, agent_id, &rfc3339_now()).ok()?;
    Some(())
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
    if !valid_agent_id(&input.agent_id) {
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
