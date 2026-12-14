//! `ivar context check`: is the context a task's agent received still current?
//!
//! Compares the `agent:<feature>/<task>` snapshot with what the sources are
//! now. A source that changed or no longer resolves marks the task
//! `context: stale`; a source the packet includes but no snapshot recorded is
//! `unknown`, never `fresh`. Nothing is cached: every hash is read again.

use std::collections::BTreeMap;
use std::io;

use serde::Serialize;

use crate::action::{Ctx, discover_hall};
use crate::domain::context::{Part, Record, Scope, SourceClass, content_hash};
use crate::domain::name::FeatureName;
use crate::domain::plan_lint::context_entries;
use crate::error::{Failure, Outcome, Report, WriteHuman};
use crate::store::layout::Layout;
use crate::store::memory::context as store;
use crate::store::memory::db::{ReadOnlyOpen, open_current_read_only};

use super::bind::valid_task;
use super::inspect::{InspectInput, inventory};
use super::task_records::{feature_roots, split_name};
use super::task_sources::{current_text, dynamic_class};

/// The schema name of `--json`.
pub const SCHEMA: &str = "ivar.context.check/1";

#[derive(Debug, Clone)]
pub struct CheckInput {
    /// `<feature>/<task>`.
    pub task: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CheckReport {
    pub schema: &'static str,
    pub task: String,
    /// `fresh`, `stale` or `unknown`.
    pub context: &'static str,
    /// When the snapshot was taken; `None` when the task has none.
    pub snapshot: Option<String>,
    /// Sources that changed or no longer resolve.
    pub stale: Vec<Stale>,
    /// Sources nothing recorded, so nothing can say they are current.
    pub unknown: Vec<String>,
    /// What the reviewer or coordinator must do, when `context` is not `fresh`.
    pub required_action: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Stale {
    pub id: String,
    pub class: String,
    /// `changed`, `removed` or `added`.
    pub why: &'static str,
}

const POLICY_ACTION: &str = "policy changed after dispatch: re-dispatch the task so the agent \
    receives the current policy, then save a new snapshot";
const SOURCE_ACTION: &str = "a source changed after dispatch: review the task against the \
    current sources or re-dispatch it, then save a new snapshot";
const UNKNOWN_ACTION: &str = "save the snapshot with `ivar context inspect --save \
    agent:<feature>/<task> --include <id>` for every include of the packet";

pub fn run(ctx: &Ctx, input: &CheckInput) -> Outcome<CheckReport> {
    let layout = discover_hall(ctx)?;
    let task = input.task.strip_prefix("agent:").unwrap_or(&input.task);
    let name = format!("agent:{task}");
    let split = split_name(&name).filter(|_| valid_task(task));
    let Some((feature, packet)) = split else {
        return Err(Failure::blocked(
            "context.invalid_task",
            "a task is named `<feature>/<task>`",
        ));
    };
    let failed =
        |e: &dyn std::fmt::Display| Failure::failed("context.snapshot_failed", e.to_string());
    let path = layout.memory_db();
    let saved = if path.exists() {
        match open_current_read_only(path.as_std_path()).map_err(|e| failed(&e))? {
            ReadOnlyOpen::Current(conn) => store::load(&conn, &name).map_err(|e| failed(&e))?,
            ReadOnlyOpen::Outdated { .. } => None,
        }
    } else {
        None
    };
    let included = included_ids(&layout, feature, packet);
    let Some((header, before)) = saved else {
        return Ok(Report::new(CheckReport {
            schema: SCHEMA,
            task: task.to_owned(),
            context: "unknown",
            snapshot: None,
            stale: Vec::new(),
            unknown: included,
            required_action: Some(UNKNOWN_ACTION),
        }));
    };
    let roots = feature_roots(&layout, feature)?;
    // Only the scopes the snapshot covers are compared: a snapshot without
    // user-level sources is not made stale by a change in the user's home.
    let user_scope = Scope::User.to_string();
    let inventory_input = InspectInput {
        hall_only: !before.iter().any(|r| r.scope == user_scope),
        ..InspectInput::default()
    };
    let now = inventory(ctx, &layout, &inventory_input, &header.model)?;
    let stale = compare(&layout, &roots, &before, &now);
    let unknown: Vec<String> = included
        .into_iter()
        .filter(|id| {
            let prefix = format!("{id}#");
            !before
                .iter()
                .any(|r| r.id == *id || r.id.starts_with(&prefix))
        })
        .collect();
    let policy = stale
        .iter()
        .any(|s| s.class == SourceClass::Policy.as_str());
    let (context, required_action) = if !stale.is_empty() {
        (
            "stale",
            Some(if policy { POLICY_ACTION } else { SOURCE_ACTION }),
        )
    } else if !unknown.is_empty() {
        ("unknown", Some(UNKNOWN_ACTION))
    } else {
        ("fresh", None)
    };
    Ok(Report::new(CheckReport {
        schema: SCHEMA,
        task: task.to_owned(),
        context,
        snapshot: Some(header.created_at),
        stale,
        unknown,
        required_action,
    }))
}

/// The `include` ids of the task's packet; empty when it cannot be read.
fn included_ids(layout: &Layout, feature: &str, task: &str) -> Vec<String> {
    let Ok(name) = FeatureName::new(feature.to_owned()) else {
        return Vec::new();
    };
    let Ok((_, text)) = super::suggest::read_task(layout, &layout.plan_dir(&name), task.to_owned())
    else {
        return Vec::new();
    };
    let mut ids: Vec<String> = context_entries(&text)
        .into_iter()
        .filter(|(kind, _, _)| kind == "include")
        .map(|(_, id, _)| id)
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// What differs between the snapshot and the sources now. Tool catalogs are
/// not rechecked: only a live MCP connection can measure them.
fn compare(
    layout: &Layout,
    roots: &BTreeMap<String, camino::Utf8PathBuf>,
    before: &[Record],
    now: &[Record],
) -> Vec<Stale> {
    let current: BTreeMap<(&str, &str), &Record> = now
        .iter()
        .map(|r| ((r.id.as_str(), r.part.as_str()), r))
        .collect();
    let mut out = Vec::new();
    for record in before {
        if record.class == SourceClass::ToolSchema.as_str() {
            continue;
        }
        let dynamic = record.scope == "task" && dynamic_class(&record.id).is_some();
        let hash = if dynamic {
            current_text(layout, roots, &record.id).map(|text| content_hash(text.as_bytes()))
        } else {
            // Repo instruction files were recorded `whole` before they were
            // measured as `body`.
            let renamed = record.part == Part::Whole.as_str()
                && record.class == SourceClass::Instruction.as_str()
                && record.scope.starts_with("repo:");
            current
                .get(&(record.id.as_str(), record.part.as_str()))
                .or_else(|| {
                    current
                        .get(&(record.id.as_str(), Part::Body.as_str()))
                        .filter(|_| renamed)
                })
                .map(|r| r.hash.clone())
        };
        let why = match hash {
            None => "removed",
            Some(hash) if hash != record.hash => "changed",
            Some(_) => continue,
        };
        out.push(Stale {
            id: record.id.clone(),
            class: record.class.clone(),
            why,
        });
    }
    // New policy matters even though the agent never saw it.
    let known: std::collections::HashSet<(&str, &str)> = before
        .iter()
        .map(|r| (r.id.as_str(), r.part.as_str()))
        .collect();
    out.extend(
        now.iter()
            .filter(|r| r.class == SourceClass::Policy.as_str())
            .filter(|r| !known.contains(&(r.id.as_str(), r.part.as_str())))
            .map(|r| Stale {
                id: r.id.clone(),
                class: r.class.clone(),
                why: "added",
            }),
    );
    out.sort_by(|a, b| (&a.id, &a.class).cmp(&(&b.id, &b.class)));
    out.dedup_by(|a, b| a.id == b.id && a.class == b.class);
    out
}

impl WriteHuman for CheckReport {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(w, "context: {} ({})", self.context, self.task)?;
        for s in &self.stale {
            writeln!(w, "  stale: {} ({}, {})", s.id, s.class, s.why)?;
        }
        for id in &self.unknown {
            writeln!(w, "  unknown: {id} (no snapshot recorded it)")?;
        }
        if let Some(action) = self.required_action {
            writeln!(w, "  required action: {action}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/context/check.rs"]
mod tests;
