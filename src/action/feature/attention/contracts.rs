//! Cross-repo contract candidates read from the code graph.

use camino::Utf8Path;

use super::ContractSuggestion;
use crate::domain::feature::Feature;
use crate::domain::name::RepoName;
use crate::store::graph::db::GraphDb;
use crate::store::layout::Layout;

/// How many contract suggestions are reported at most.
const MAX_SUGGESTIONS: usize = 10;

/// Pairs of repos the graph links across repos, at most
/// [`MAX_SUGGESTIONS`], strongest first. A missing, old or unreadable graph
/// yields none, and never changes any other item.
pub(super) fn contract_suggestions(layout: &Layout, root: &Feature) -> Vec<ContractSuggestion> {
    let path = layout.graph_db();
    if !Utf8Path::new(path.as_str()).exists() {
        return Vec::new();
    }
    let Ok(db) = GraphDb::open_read_only(path.as_std_path()) else {
        return Vec::new();
    };
    let Ok(mut stmt) = db.conn().prepare(
        "SELECT e.repo, s.repo, e.kind, MAX(e.confidence), COUNT(*)
         FROM edges e JOIN symbols s ON s.id = e.to_symbol_id
         WHERE e.repo != s.repo
         GROUP BY e.repo, s.repo, e.kind
         ORDER BY MAX(e.confidence) DESC, COUNT(*) DESC, e.repo, s.repo, e.kind",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, f64>(3)?,
            row.get::<_, i64>(4)?,
        ))
    }) else {
        return Vec::new();
    };
    rows.flatten()
        .filter_map(|(from, to, kind, confidence, edges)| {
            let (from, to) = (RepoName::new(from).ok()?, RepoName::new(to).ok()?);
            (root.promotions.contains_key(&from) || root.promotions.contains_key(&to)).then(|| {
                ContractSuggestion {
                    from,
                    to,
                    kind,
                    confidence,
                    edges: u64::try_from(edges).unwrap_or(0),
                }
            })
        })
        .take(MAX_SUGGESTIONS)
        .collect()
}
