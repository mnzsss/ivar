//! The dynamic sources of a task's `agent:<feature>/<task>` snapshot: the
//! `instruction:`, `memory:` and `graph:` ids its packet includes.

use std::collections::BTreeMap;

use camino::Utf8PathBuf;

use crate::domain::context::{Record, content_hash};
use crate::domain::feature::Feature;
use crate::domain::name::FeatureName;
use crate::error::{Failure, Warning};
use crate::infra::tokenize;
use crate::store::layout::Layout;
use crate::store::memory::context as snapshots;
use crate::store::memory::db::MemoryDb;
use crate::store::memory::task_attempts;

use super::snapshot;
use super::task_sources::{current_text, dynamic_class, roots};

/// Scope of a record kept for one task.
const SCOPE: &str = "task";
/// The part of a whole file.
const PART: &str = "body";

/// `(feature, task)` of an `agent:<feature>/<task>` snapshot name.
pub(super) fn split_name(name: &str) -> Option<(&str, &str)> {
    let (feature, task) = name.strip_prefix("agent:")?.split_once('/')?;
    (!feature.is_empty() && !task.is_empty() && !task.contains('/')).then_some((feature, task))
}

/// The roots of a feature's repos, empty when the feature is gone.
pub(super) fn feature_roots(
    layout: &Layout,
    feature: &str,
) -> Result<BTreeMap<String, Utf8PathBuf>, Failure> {
    let Ok(name) = FeatureName::new(feature.to_owned()) else {
        return Ok(BTreeMap::new());
    };
    match Feature::read(layout, &name)? {
        Some(feature) => roots(layout, &feature),
        None => Ok(BTreeMap::new()),
    }
}

/// One record per include id that is dynamic, not in the inventory yet and
/// resolves; a warning for each that does not resolve.
pub(super) fn records(
    layout: &Layout,
    name: &str,
    model: &str,
    includes: &[String],
    inventory: &[Record],
) -> Result<(Vec<Record>, Vec<Warning>), Failure> {
    if includes.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let Some((feature, _)) = split_name(name) else {
        return Err(Failure::blocked(
            "context.include_needs_task",
            "`--include` records task context: save as `agent:<feature>/<task>`",
        ));
    };
    let roots = feature_roots(layout, feature)?;
    let mut out: Vec<Record> = Vec::new();
    let mut warnings = Vec::new();
    for id in includes {
        let known = |r: &Record| r.id == *id || r.id.starts_with(&format!("{id}#"));
        if inventory.iter().any(known) || out.iter().any(known) {
            continue;
        }
        let measured =
            dynamic_class(id).and_then(|class| Some((class, current_text(layout, &roots, id)?)));
        let Some((class, text)) = measured else {
            warnings.push(
                Warning::new(
                    "context.include_unresolved",
                    id.clone(),
                    "does not resolve, so it is not recorded and its staleness cannot be detected",
                )
                .advisory(),
            );
            continue;
        };
        let tokens = tokenize::estimate(model, &text);
        out.push(Record {
            id: id.clone(),
            part: PART.to_owned(),
            class: class.to_owned(),
            scope: SCOPE.to_owned(),
            hash: content_hash(text.as_bytes()),
            bytes: tokens.bytes,
            tokens: crate::domain::context::TokenRange {
                min: tokens.min,
                max: tokens.max,
            },
            basis: tokens.basis.key(),
            counted: false,
        });
    }
    Ok((out, warnings))
}

/// Add the includes it lacks to the snapshot kept under `name`, unless an agent
/// is bound to the task: that one never received them. Every hash already kept
/// stays. `None` when nothing is kept yet.
///
/// An outdated store is migrated first, as a save would, so an upgrade between a
/// start and its resume hides nothing. A store that cannot be read is an error,
/// so nothing in it is replaced.
pub(super) fn add_includes(
    layout: &Layout,
    name: &str,
    includes: &[String],
) -> Result<Option<Vec<Warning>>, Failure> {
    let path = layout.memory_db();
    if !path.exists() {
        return Ok(None);
    }
    let failed =
        |e: &dyn std::fmt::Display| Failure::failed("context.snapshot_failed", e.to_string());
    let db = MemoryDb::open(path.as_std_path()).map_err(|e| failed(&e))?;
    let Some((header, mut kept)) = snapshots::load(db.conn(), name).map_err(|e| failed(&e))? else {
        return Ok(None);
    };
    let task = name.strip_prefix("agent:").unwrap_or(name);
    let attempts = task_attempts::all(db.conn()).map_err(|e| failed(&e))?;
    if attempts.iter().any(|attempt| attempt.task == task) {
        return Ok(Some(Vec::new()));
    }
    let (added, warnings) = records(layout, name, &header.model, includes, &kept)?;
    if !added.is_empty() {
        kept.extend(added);
        snapshot::save_named(layout, name, &header.model, &kept)?;
    }
    Ok(Some(warnings))
}
