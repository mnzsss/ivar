//! What a session consumed, split by agent: total, per agent, retries and
//! independent tasks. Correlation is by `agent_id` alone, never by time.

use std::collections::BTreeMap;
use std::io;

use serde::Serialize;

use crate::domain::context::usage::{Harness, Request};
use crate::store::memory::task_attempts::Attempt;

use super::report::Count;

/// Why Codex usage cannot be attributed to a task.
pub(super) const CODEX_REASON: &str = "codex: no agent_id in rollout";
/// Why a subagent's usage matches no task.
pub(super) const UNBOUND_REASON: &str = "no agent_id at dispatch";

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct Sum {
    pub requests: u64,
    pub input: u64,
    pub cached: Count,
    pub output: u64,
}

impl Default for Count {
    fn default() -> Self {
        Self(Some(0))
    }
}

impl Sum {
    fn add(&mut self, r: &Request) {
        self.requests += 1;
        self.input += r.input;
        self.output += r.output;
        self.cached = Count(self.cached.0.zip(r.cache_read).map(|(a, b)| a + b));
    }
}

/// A figure that is `unknown` when the harness cannot say.
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum Known<T> {
    Unknown(&'static str),
    Value(T),
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentRow {
    /// `main` for the session's own agent.
    pub agent: String,
    /// `main`, `attempt` (a task's first agent), `retry` or `unattributed`.
    pub role: &'static str,
    pub task: Option<String>,
    pub attempt: Option<u64>,
    #[serde(flatten)]
    pub usage: Sum,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskRow {
    /// `<feature>/<task>`: one independent task.
    pub task: String,
    pub agents: Vec<String>,
    /// The sum over its bound agents, retries included.
    #[serde(flatten)]
    pub usage: Sum,
}

#[derive(Debug, Clone, Serialize)]
pub struct Unattributed {
    pub reason: &'static str,
    pub usage: Known<Sum>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Consumption {
    pub total: Sum,
    pub per_agent: Vec<AgentRow>,
    /// The second and later agents of each task, in their own column.
    pub retries: Known<Sum>,
    pub independent_tasks: Known<Vec<TaskRow>>,
    pub unattributed: Unattributed,
    /// How harness request retries are counted: Claude Code requests are
    /// deduplicated by `requestId`; Codex and the gateway cannot say.
    pub request_retries: &'static str,
}

#[must_use]
pub(super) fn compute(harness: Harness, requests: &[Request], attempts: &[Attempt]) -> Consumption {
    let mut total = Sum::default();
    requests.iter().for_each(|r| total.add(r));
    let request_retries = match harness {
        Harness::ClaudeCode => "deduplicated by requestId",
        Harness::Codex => "unknown",
    };
    if harness == Harness::Codex {
        // The rollout carries no `agent_id`: nothing says which request is
        // a subagent's or a task's, and ivar never guesses.
        return Consumption {
            total,
            per_agent: Vec::new(),
            retries: Known::Unknown("unknown"),
            independent_tasks: Known::Unknown("unknown"),
            unattributed: Unattributed {
                reason: CODEX_REASON,
                usage: Known::Unknown("unknown"),
            },
            request_retries,
        };
    }
    let mut by_agent: BTreeMap<&str, Sum> = BTreeMap::new();
    for r in requests {
        by_agent.entry(r.agent_id.as_str()).or_default().add(r);
    }
    let bound: BTreeMap<&str, &Attempt> =
        attempts.iter().map(|a| (a.agent_id.as_str(), a)).collect();
    let mut per_agent = Vec::new();
    let mut retries = Sum::default();
    let mut unattributed = Sum::default();
    let mut tasks: BTreeMap<&str, (Vec<String>, Sum)> = BTreeMap::new();
    for (agent, usage) in by_agent {
        let merge = |into: &mut Sum| {
            into.requests += usage.requests;
            into.input += usage.input;
            into.output += usage.output;
            into.cached = Count(into.cached.0.zip(usage.cached.0).map(|(a, b)| a + b));
        };
        if agent.is_empty() {
            per_agent.push(AgentRow {
                agent: "main".to_owned(),
                role: "main",
                task: None,
                attempt: None,
                usage,
            });
            continue;
        }
        let Some(attempt) = bound.get(agent) else {
            merge(&mut unattributed);
            per_agent.push(AgentRow {
                agent: agent.to_owned(),
                role: "unattributed",
                task: None,
                attempt: None,
                usage,
            });
            continue;
        };
        let retry = attempt.attempt > 1;
        if retry {
            merge(&mut retries);
        }
        let entry = tasks.entry(attempt.task.as_str()).or_default();
        entry.0.push(agent.to_owned());
        merge(&mut entry.1);
        per_agent.push(AgentRow {
            agent: agent.to_owned(),
            role: if retry { "retry" } else { "attempt" },
            task: Some(attempt.task.clone()),
            attempt: Some(attempt.attempt),
            usage,
        });
    }
    Consumption {
        total,
        per_agent,
        retries: Known::Value(retries),
        independent_tasks: Known::Value(
            tasks
                .into_iter()
                .map(|(task, (agents, usage))| TaskRow {
                    task: task.to_owned(),
                    agents,
                    usage,
                })
                .collect(),
        ),
        unattributed: Unattributed {
            reason: UNBOUND_REASON,
            usage: Known::Value(unattributed),
        },
        request_retries,
    }
}

impl Consumption {
    pub fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        let line = |s: &Sum| {
            format!(
                "{} requests, {} input ({} cached), {} output",
                s.requests, s.input, s.cached, s.output
            )
        };
        writeln!(w, "  consumption: total {}", line(&self.total))?;
        for a in &self.per_agent {
            let task = a.task.as_deref().map_or(String::new(), |t| {
                format!(" [{t}, attempt {}]", a.attempt.unwrap_or_default())
            });
            writeln!(w, "    {} {}{task}: {}", a.role, a.agent, line(&a.usage))?;
        }
        match &self.retries {
            Known::Value(s) => writeln!(w, "    retries: {}", line(s))?,
            Known::Unknown(u) => writeln!(w, "    retries: {u}")?,
        }
        match &self.independent_tasks {
            Known::Value(rows) => {
                for t in rows {
                    writeln!(w, "    task {}: {}", t.task, line(&t.usage))?;
                }
            }
            Known::Unknown(u) => writeln!(w, "    independent tasks: {u}")?,
        }
        match &self.unattributed.usage {
            Known::Value(s) if s.requests == 0 => {}
            Known::Value(s) => writeln!(
                w,
                "    unattributed ({}): {}",
                self.unattributed.reason,
                line(s)
            )?,
            Known::Unknown(u) => {
                writeln!(w, "    unattributed ({}): {u}", self.unattributed.reason)?
            }
        }
        writeln!(w, "    request retries: {}", self.request_retries)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/context/consumption.rs"]
mod tests;
