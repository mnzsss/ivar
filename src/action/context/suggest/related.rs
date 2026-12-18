use super::{Candidate, Roots, SuggestReport, TaskPath, file_text, task_sources};
use crate::store::graph::db::GraphDb;
use crate::store::layout::Layout;
use crate::store::memory::{anchors, db};

pub(super) fn memory(
    report: &mut SuggestReport,
    layout: &Layout,
    paths: &[TaskPath],
    packet: &str,
) {
    use crate::domain::memory_page::{PageKind, has_number_prefix, is_kebab};
    use crate::domain::memory_review::is_durable_page;
    use crate::store::memory::page_source;
    use std::collections::HashMap;
    let mut cache = HashMap::new();
    let mut read = |page: &str| -> Option<String> {
        cache
            .entry(page.to_owned())
            .or_insert_with(|| {
                let id = page.strip_prefix("docs/memory/")?.strip_suffix(".md")?;
                let (kind, slug) = id.split_once('/')?;
                let kind = PageKind::parse(kind).filter(|k| k.is_durable())?;
                if !is_durable_page(page)
                    || !task_sources::relative(page)
                    || !is_kebab(slug)
                    || (kind.numbered() && !has_number_prefix(slug))
                {
                    return None;
                }
                page_source::read_shared(layout.root(), page)
            })
            .clone()
    };
    for (index, page) in super::memories::references(packet).into_iter().enumerate() {
        if page.starts_with(".ivar/memory-local/") {
            continue;
        }
        if let Some(text) = read(&page) {
            let Some(id) = page
                .strip_prefix("docs/memory/")
                .and_then(|p| p.strip_suffix(".md"))
            else {
                continue;
            };
            report.add(Candidate::new(
                format!("memory:{id}"),
                page,
                "hall".into(),
                "Named in Memory refs".into(),
                false,
                Some(&text),
            ));
        } else {
            report.note(
                report.task.clone(),
                "unavailable",
                format!(
                    "Memory reference {} unavailable: invalid or inaccessible shared page",
                    index + 1
                ),
            );
        }
    }
    let files: Vec<_> = paths
        .iter()
        .map(|path| (path.repo.clone(), path.path.clone()))
        .collect();
    let matches = match db::open_current_read_only(layout.memory_db().as_std_path()) {
        Ok(db::ReadOnlyOpen::Current(conn)) => anchors::suggested_files(&conn, &files).ok(),
        _ => None,
    };
    let Some(matches) = matches else {
        report.note(
            "memory.db",
            "unavailable",
            "The memory anchor index could not be read",
        );
        return;
    };
    for (page, repo, path) in matches {
        if let Some(text) = read(&page) {
            let Some(id) = page
                .strip_prefix("docs/memory/")
                .and_then(|p| p.strip_suffix(".md"))
            else {
                continue;
            };
            report.add(Candidate::new(
                format!("memory:{id}"),
                page,
                format!("repo:{repo}"),
                format!("Anchored to {repo}:{path}"),
                false,
                Some(&text),
            ));
        } else {
            report.note(
                "memory.db",
                "unavailable",
                "An anchored memory page is unavailable",
            );
        }
    }
}

pub(super) fn graph(
    report: &mut SuggestReport,
    layout: &Layout,
    roots: &Roots,
    paths: &[TaskPath],
) {
    let Ok(graph) = GraphDb::open_task_view(layout.graph_db().as_std_path()) else {
        report.note(
            "graph.db",
            "unavailable",
            "The code graph could not be read",
        );
        return;
    };
    let Ok(indexed_roots) = graph.task_checkouts(roots) else {
        report.note(
            "graph.db",
            "unavailable",
            "Indexed checkouts could not be resolved",
        );
        return;
    };
    for task in paths {
        if !indexed_roots.contains(&task.repo) {
            report.note(
                format!("{}:{}", task.repo, task.path),
                "unavailable",
                "The checkout is absent from the code graph",
            );
            continue;
        }
        let Ok(neighbours) = graph.task_neighbours(&task.repo, &task.path) else {
            report.note(
                "graph.db",
                "unavailable",
                "Graph neighbours could not be read",
            );
            continue;
        };
        if !graph
            .task_file_indexed(&task.repo, &task.path)
            .unwrap_or(false)
        {
            report.note(
                format!("{}:{}", task.repo, task.path),
                "unavailable",
                "Task path is absent from the indexed checkout",
            );
        }
        for (repo, path) in neighbours {
            if !task_sources::relative(&path) {
                report.note(
                    "graph.db",
                    "excluded",
                    "Neighbour has an unsupported context ID path",
                );
                continue;
            }
            let Some(root) = roots.get(&repo).filter(|_| indexed_roots.contains(&repo)) else {
                report.note(
                    "graph.db",
                    "excluded",
                    "A neighbour belongs to a different checkout",
                );
                continue;
            };
            let origin = format!("{repo}/{path}");
            let text = task_sources::confined(root, &path).and_then(|file| file_text(&file));
            let mut candidate = Candidate::new(
                format!("graph:{origin}"),
                origin,
                format!("repo:{repo}"),
                format!("Direct graph neighbour of {}:{}", task.repo, task.path),
                false,
                text.as_deref(),
            );
            if text.is_none() {
                candidate.status = "unavailable";
                candidate.reasons.insert(
                    "Graph neighbour could not be read from the checkout or exceeds the read limit"
                        .to_owned(),
                );
            }
            report.add(candidate);
        }
    }
}
