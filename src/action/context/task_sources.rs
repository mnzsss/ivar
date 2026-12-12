//! Resolve dynamic task context IDs against the hall and feature checkouts.

use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Component, Utf8Path, Utf8PathBuf};

use crate::action::{read_manifest, session::base_view};
use crate::domain::context::SourceClass;
use crate::domain::feature::Feature;
use crate::domain::name::FeatureName;
use crate::domain::plan_lint::{PacketSource, context_references};
use crate::error::Failure;
use crate::infra::fs;
use crate::store::{graph::db::GraphDb, layout::Layout};

pub(crate) fn relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', '#', ':'])
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && Utf8Path::new(path)
            .components()
            .all(|part| matches!(part, Utf8Component::Normal(_)))
}

pub(super) fn confined(root: &Utf8Path, path: &str) -> Option<Utf8PathBuf> {
    if !relative(path) {
        return None;
    }
    let root = fs::canonicalize(root).ok()?;
    let file = fs::canonicalize(&root.join(path)).ok()?;
    file.starts_with(&root).then_some(file)
}

pub(super) fn roots(
    layout: &Layout,
    feature: &Feature,
) -> Result<BTreeMap<String, Utf8PathBuf>, Failure> {
    Ok(read_manifest(layout)?
        .repos()
        .iter()
        .filter_map(|repo| {
            let name = repo.name();
            let root = if feature.promotions.contains_key(name) {
                layout.repo_worktree(name, &feature.branch)
            } else {
                base_view::resolve_on_disk(layout, repo, feature).ok()?.1
            };
            Some((name.to_string(), root))
        })
        .collect())
}

pub(super) fn memory_file(layout: &Layout, path: &str) -> Option<Utf8PathBuf> {
    let (kind, slug) = path.split_once('/')?;
    if kind.is_empty() || slug.contains('/') || !relative(path) {
        return None;
    }
    confined(&layout.docs_memory_dir(), &format!("{path}.md")).filter(|file| file.is_file())
}

pub(crate) fn static_ids(
    layout: &Layout,
    feature: &FeatureName,
) -> Result<BTreeSet<String>, Failure> {
    let mut ids = super::catalog::collect(
        layout,
        super::inspect::DEFAULT_MODEL,
        false,
        super::catalog::connect,
    )?
    .into_iter()
    .map(|item| item.source.id.to_string())
    .collect::<BTreeSet<_>>();
    if let Some(feature) = Feature::read(layout, feature)? {
        let roots = roots(layout, &feature)?.into_iter().collect::<Vec<_>>();
        ids.extend(
            super::scan::walk(layout, &roots, None)
                .items
                .into_iter()
                .map(|item| item.source.id.to_string()),
        );
    }
    Ok(ids)
}

pub(crate) fn resolve(
    layout: &Layout,
    feature: &FeatureName,
    packets: &[PacketSource],
) -> Result<BTreeSet<String>, Failure> {
    let ids: BTreeSet<_> = packets.iter().flat_map(context_references).collect();
    let Some(feature) = Feature::read(layout, feature)? else {
        return Ok(BTreeSet::new());
    };
    let roots = roots(layout, &feature)?;
    let graph = ids
        .iter()
        .any(|id| id.starts_with("graph:"))
        .then(|| GraphDb::open_task_view(layout.graph_db().as_std_path()).ok())
        .flatten();
    let indexed = graph
        .as_ref()
        .and_then(|db| db.task_checkouts(&roots).ok())
        .unwrap_or_default();
    Ok(ids
        .into_iter()
        .filter(|id| {
            let Some((prefix, path)) = id.split_once(':') else {
                return false;
            };
            if prefix == "memory" {
                return memory_file(layout, path).is_some();
            }
            let Some((repo, path)) = path.split_once('/') else {
                return false;
            };
            match prefix {
                "instruction"
                    if matches!(
                        Utf8Path::new(path).file_name(),
                        Some("AGENTS.md" | "CLAUDE.md")
                    ) =>
                {
                    roots
                        .get(repo)
                        .and_then(|root| confined(root, path))
                        .is_some_and(|path| path.is_file())
                }
                "graph" if relative(path) => graph.as_ref().is_some_and(|db| {
                    indexed.contains(repo) && db.task_file_indexed(repo, path).unwrap_or(false)
                }),
                _ => false,
            }
        })
        .collect())
}

/// The class a dynamic task id is recorded under, `None` for any other id.
pub(super) fn dynamic_class(id: &str) -> Option<&'static str> {
    match id.split_once(':')?.0 {
        "instruction" => Some(SourceClass::Instruction.as_str()),
        "memory" => Some(SourceClass::Memory.as_str()),
        "graph" => Some(SourceClass::External.as_str()),
        _ => None,
    }
}

/// The text a dynamic id names right now, through the same helpers `resolve`
/// uses. `None` when it does not resolve: a graph id is the file it names, its
/// index state is not part of the answer.
pub(super) fn current_text(
    layout: &Layout,
    roots: &BTreeMap<String, Utf8PathBuf>,
    id: &str,
) -> Option<String> {
    let (prefix, path) = id.split_once(':')?;
    let file = if prefix == "memory" {
        memory_file(layout, path)?
    } else {
        let (repo, path) = path.split_once('/')?;
        match prefix {
            "instruction"
                if matches!(
                    Utf8Path::new(path).file_name(),
                    Some("AGENTS.md" | "CLAUDE.md")
                ) => {}
            "graph" => {}
            _ => return None,
        }
        confined(roots.get(repo)?, path).filter(|file| file.is_file())?
    };
    let meta = fs::stat(&file).ok().flatten()?;
    if !meta.is_file() || meta.len() > super::scan::MAX_FILE_BYTES {
        return None;
    }
    fs::read_text(&file).ok().flatten()
}
