//! Page anchors: resolving citations against the graph base layer and reading them back.

use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8Path;
use rusqlite::{Connection, Transaction, params};

use crate::domain::memory_anchor::{
    Anchor, AnchorView, Candidate, MEMORY_DOCS_PREFIX, RelatedPage,
};
use crate::domain::memory_page::Tier;
use crate::domain::memory_rank::tier_tie_break_weight;
use crate::domain::memory_review::is_durable_page;

const BASE_REPO: &str = "instr(f.repo, '/') = 0";

const BROKEN: &str =
    "(NOT EXISTS (SELECT 1 FROM graph.files f WHERE f.repo = a.repo AND f.path = a.path)
    OR (a.symbol IS NOT NULL AND NOT EXISTS (
        SELECT 1 FROM graph.symbols s JOIN graph.files f ON f.id = s.file_id
         WHERE f.repo = a.repo AND f.path = a.path AND s.name = a.symbol)))";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphAttach {
    Missing,
    Attached,
    Unreadable,
}

impl GraphAttach {
    pub fn is_attached(self) -> bool {
        self == Self::Attached
    }
}

/// Attaches `graph_db` read-only as `graph`.
/// `ATTACH` is refused inside an open transaction, so callers attach before `BEGIN`.
pub fn attach_graph(conn: &Connection, graph_db: &Utf8Path) -> GraphAttach {
    attach_graph_with(conn, graph_db, "mode=ro")
}

/// [`attach_graph`] for a read that must leave no file behind: a graph nothing
/// has open (no `-shm`, no `-journal`, nothing in the `-wal`) is attached
/// `immutable`, so `SQLite` does not create the `-shm` and `-wal` a plain
/// read-only attach of a WAL database would.
pub fn attach_graph_untouched(conn: &Connection, graph_db: &Utf8Path) -> GraphAttach {
    let sidecar = |suffix: &str| std::fs::metadata(format!("{graph_db}{suffix}")).ok();
    let nothing_open = sidecar("-shm").is_none()
        && sidecar("-journal").is_none()
        && sidecar("-wal").is_none_or(|meta| meta.len() == 0);
    attach_graph_with(
        conn,
        graph_db,
        if nothing_open {
            "immutable=1"
        } else {
            "mode=ro"
        },
    )
}

fn attach_graph_with(conn: &Connection, graph_db: &Utf8Path, query: &str) -> GraphAttach {
    match graph_db.symlink_metadata() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return GraphAttach::Missing,
        Err(_) => return GraphAttach::Unreadable,
        Ok(_) => {}
    }
    let escaped = graph_db
        .as_str()
        .replace('%', "%25")
        .replace('?', "%3f")
        .replace('#', "%23");
    if conn
        .execute(
            "ATTACH DATABASE ?1 AS graph",
            [format!("file:{escaped}?{query}")],
        )
        .is_err()
    {
        return GraphAttach::Unreadable;
    }
    let readable = conn
        .query_row("SELECT count(*) FROM graph.files", [], |r| {
            r.get::<_, i64>(0)
        })
        .is_ok();
    if !readable {
        detach_graph(conn);
        return GraphAttach::Unreadable;
    }
    GraphAttach::Attached
}

/// Like [`attach_graph`], but an empty graph counts as unavailable: anchoring against it would resolve nothing.
pub fn attach_indexed_graph(conn: &Connection, graph_db: &Utf8Path) -> bool {
    if !attach_graph(conn, graph_db).is_attached() {
        return false;
    }
    let indexed = conn
        .query_row("SELECT EXISTS(SELECT 1 FROM graph.files)", [], |r| {
            r.get::<_, bool>(0)
        })
        .unwrap_or(false);
    if !indexed {
        detach_graph(conn);
    }
    indexed
}

pub fn detach_graph(conn: &Connection) {
    let _ = conn.execute_batch("DETACH DATABASE graph");
}

fn path_hits(
    tx: &Transaction<'_>,
    repo: Option<&str>,
    path: &str,
) -> rusqlite::Result<Vec<(String, String)>> {
    let mut hits = Vec::new();
    let mut collect = |sql: &str, args: &[&dyn rusqlite::ToSql]| -> rusqlite::Result<()> {
        let mut stmt = tx.prepare(sql)?;
        for row in stmt.query_map(args, |r| Ok((r.get(0)?, r.get(1)?)))? {
            hits.push(row?);
        }
        Ok(())
    };
    let by_repo = "SELECT f.repo, f.path FROM graph.files f WHERE f.repo = ?1 AND f.path = ?2";
    if let Some(repo) = repo {
        collect(by_repo, &[&repo, &path])?;
        return Ok(hits);
    }
    collect(
        &format!("SELECT f.repo, f.path FROM graph.files f WHERE f.path = ?1 AND {BASE_REPO}"),
        &[&path],
    )?;
    if let Some((first, rest)) = path.split_once('/') {
        collect(&format!("{by_repo} AND {BASE_REPO}"), &[&first, &rest])?;
    }
    Ok(hits)
}

/// Returns the `(repo, path)` pairs defining `name`, optionally within `scope`.
fn symbol_hits(
    tx: &Transaction<'_>,
    scope: Option<&str>,
    name: &str,
) -> rusqlite::Result<Vec<(String, String)>> {
    let sql = format!(
        "SELECT DISTINCT f.repo, f.path FROM graph.symbols s JOIN graph.files f ON f.id = s.file_id
          WHERE s.name = ?1 AND (?2 IS NULL OR s.scope = ?2) AND {BASE_REPO}"
    );
    let mut stmt = tx.prepare(&sql)?;
    let rows = stmt.query_map(params![name, scope], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

/// Resolves candidates against the graph base layer; needs `graph` attached.
/// A resolved path anchor is required for plain words and disambiguates other citations.
///
/// # Errors
///
/// Returns the `SQLite` error from the graph lookups.
pub fn resolve(tx: &Transaction<'_>, candidates: &[Candidate]) -> rusqlite::Result<Vec<Anchor>> {
    let mut resolved = BTreeSet::new();
    let mut ambiguous_paths = Vec::new();
    let mut uncertain_symbols = Vec::new();
    for candidate in candidates {
        match candidate {
            Candidate::Path { repo, path } => {
                let mut hits = path_hits(tx, repo.as_deref(), path)?;
                hits.sort();
                hits.dedup();
                match hits.as_slice() {
                    [] => {}
                    [(repo, path)] => {
                        resolved.insert(Anchor {
                            repo: repo.clone(),
                            path: path.clone(),
                            symbol: None,
                        });
                    }
                    _ => ambiguous_paths.push(hits),
                }
            }
            Candidate::Symbol { scope, name, plain } => {
                // A unique definition can still be an incidental match for a plain word.
                // Dropping real bare citations without their file is intentional.
                let hits = symbol_hits(tx, scope.as_deref(), name)?;
                match hits.as_slice() {
                    [] => {}
                    [(repo, path)] if !plain => {
                        resolved.insert(Anchor {
                            repo: repo.clone(),
                            path: path.clone(),
                            symbol: Some(name.clone()),
                        });
                    }
                    _ => uncertain_symbols.push((name.clone(), hits)),
                }
            }
        }
    }
    let path_repos = |resolved: &BTreeSet<Anchor>| -> BTreeSet<(String, String)> {
        resolved
            .iter()
            .filter(|a| a.symbol.is_none())
            .map(|a| (a.repo.clone(), a.path.clone()))
            .collect()
    };
    let known = path_repos(&resolved);
    for hits in ambiguous_paths {
        let kept: Vec<_> = hits
            .into_iter()
            .filter(|(repo, _)| known.iter().any(|(r, _)| r == repo))
            .collect();
        if let [(repo, path)] = kept.as_slice() {
            resolved.insert(Anchor {
                repo: repo.clone(),
                path: path.clone(),
                symbol: None,
            });
        }
    }
    let known = path_repos(&resolved);
    for (name, hits) in uncertain_symbols {
        for (repo, path) in hits {
            if known.contains(&(repo.clone(), path.clone())) {
                resolved.insert(Anchor {
                    repo,
                    path,
                    symbol: Some(name.clone()),
                });
            }
        }
    }
    Ok(resolved.into_iter().collect())
}

/// # Errors
///
/// Returns the `SQLite` error; the caller decides whether to roll `tx` back.
pub fn replace_anchors(
    tx: &Transaction<'_>,
    page_path: &str,
    anchors: &[Anchor],
) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM page_anchors WHERE page_path = ?1", [page_path])?;
    let mut insert = tx.prepare(
        "INSERT INTO page_anchors (page_path, repo, path, symbol) VALUES (?1, ?2, ?3, ?4)",
    )?;
    for a in anchors {
        insert.execute(params![page_path, a.repo, a.path, a.symbol])?;
    }
    Ok(())
}

/// # Errors
///
/// Returns the `SQLite` error.
pub fn set_pending(tx: &Transaction<'_>, page_path: &str, pending: bool) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE pages SET anchors_pending = ?2 WHERE path = ?1",
        params![page_path, pending],
    )?;
    Ok(())
}

/// # Errors
///
/// Returns the `SQLite` error.
pub fn pending_paths(tx: &Transaction<'_>) -> rusqlite::Result<Vec<String>> {
    let mut stmt = tx.prepare("SELECT path FROM pages WHERE anchors_pending = 1 ORDER BY path")?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    rows.collect()
}

/// # Errors
///
/// Returns the `SQLite` error.
pub fn pending_count(conn: &Connection) -> rusqlite::Result<usize> {
    conn.query_row(
        "SELECT count(*) FROM pages WHERE anchors_pending = 1",
        [],
        |r| r.get(0),
    )
}

/// Paths of the pages with at least one anchor broken against the attached graph.
///
/// # Errors
///
/// Returns the `SQLite` error.
pub fn pages_with_broken_anchors(conn: &Connection) -> rusqlite::Result<BTreeSet<String>> {
    let sql = format!("SELECT DISTINCT a.page_path FROM page_anchors a WHERE {BROKEN}");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    rows.collect()
}

/// Anchors of a page, broken ones first. Without the graph attached none is reported broken.
///
/// # Errors
///
/// Returns the `SQLite` error.
pub fn anchors_for(
    conn: &Connection,
    page_path: &str,
    graph_attached: bool,
    limit: usize,
) -> rusqlite::Result<Vec<AnchorView>> {
    let broken = if graph_attached { BROKEN } else { "0" };
    let sql = format!(
        "SELECT a.repo, a.path, a.symbol, {broken} FROM page_anchors a WHERE a.page_path = ?1"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([page_path], |r| {
        Ok(AnchorView {
            repo: r.get(0)?,
            path: r.get(1)?,
            symbol: r.get(2)?,
            broken: r.get(3)?,
        })
    })?;
    let mut views = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    views.sort_by(|a, b| {
        b.broken
            .cmp(&a.broken)
            .then_with(|| (&a.repo, &a.path, &a.symbol).cmp(&(&b.repo, &b.path, &b.symbol)))
    });
    views.truncate(limit);
    Ok(views)
}

fn anchor_tokens(path: &str, symbol: Option<&str>) -> BTreeSet<String> {
    let mut tokens: BTreeSet<String> = path.split('/').map(str::to_lowercase).collect();
    if let Some(name) = path.rsplit('/').next()
        && let Some((stem, _)) = name.rsplit_once('.')
    {
        tokens.insert(stem.to_lowercase());
    }
    if let Some(symbol) = symbol {
        tokens.insert(symbol.to_lowercase());
    }
    tokens
}

/// Pages whose anchors match query terms, as `(page_path, terms_matched, anchors_matched)`, best first.
///
/// # Errors
///
/// Returns the `SQLite` error.
pub fn match_terms(
    conn: &Connection,
    terms: &[String],
) -> rusqlite::Result<Vec<(String, usize, usize)>> {
    let terms: BTreeSet<String> = terms.iter().map(|t| t.to_lowercase()).collect();
    let mut stmt = conn.prepare("SELECT page_path, path, symbol FROM page_anchors")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
        ))
    })?;
    let mut pages: BTreeMap<String, (BTreeSet<String>, usize)> = BTreeMap::new();
    for row in rows {
        let (page, path, symbol) = row?;
        let tokens = anchor_tokens(&path, symbol.as_deref());
        let matched: Vec<_> = terms
            .iter()
            .filter(|t| tokens.contains(*t))
            .cloned()
            .collect();
        if matched.is_empty() {
            continue;
        }
        let entry = pages.entry(page).or_default();
        entry.0.extend(matched);
        entry.1 += 1;
    }
    let mut out: Vec<_> = pages
        .into_iter()
        .map(|(p, (t, a))| (p, t.len(), a))
        .collect();
    out.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then(b.2.cmp(&a.2))
            .then_with(|| a.0.cmp(&b.0))
    });
    Ok(out)
}

/// Anchors whose file or symbol vanished from the graph; needs `graph` attached.
///
/// # Errors
///
/// Returns the `SQLite` error.
pub fn broken_anchors(conn: &Connection) -> rusqlite::Result<Vec<(String, Anchor)>> {
    let sql = format!(
        "SELECT a.page_path, a.repo, a.path, a.symbol FROM page_anchors a WHERE {BROKEN}
          ORDER BY a.page_path, a.repo, a.path, a.symbol"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get(0)?,
            Anchor {
                repo: r.get(1)?,
                path: r.get(2)?,
                symbol: r.get(3)?,
            },
        ))
    })?;
    rows.collect()
}

/// Durable pages anchored to any of `files`, most anchors first.
///
/// # Errors
///
/// Returns the `SQLite` error.
pub fn related_pages(
    conn: &Connection,
    files: &[(String, String)],
    limit: usize,
) -> rusqlite::Result<Vec<RelatedPage>> {
    let mut stmt = conn.prepare(
        "SELECT p.path, p.kind, p.title, p.tier, a.repo, a.path
           FROM page_anchors a JOIN pages p ON p.path = a.page_path
          WHERE a.page_path LIKE ?1
            AND (p.expires_at IS NULL OR p.expires_at > strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
    )?;
    let rows = stmt.query_map([format!("{MEMORY_DOCS_PREFIX}%")], |r| {
        Ok((
            RelatedPage {
                path: r.get(0)?,
                kind: r.get(1)?,
                title: r.get(2)?,
                anchors: 0,
            },
            r.get::<_, String>(3)?,
            (r.get::<_, String>(4)?, r.get::<_, String>(5)?),
        ))
    })?;
    let mut pages: BTreeMap<String, (RelatedPage, f64)> = BTreeMap::new();
    for row in rows {
        let (page, tier, file) = row?;
        if !files.contains(&file) {
            continue;
        }
        let weight = tier_tie_break_weight(Tier::parse(&tier).unwrap_or(Tier::Working));
        pages
            .entry(page.path.clone())
            .or_insert((page, weight))
            .0
            .anchors += 1;
    }
    let mut out: Vec<_> = pages.into_values().collect();
    out.sort_by(|a, b| {
        b.0.anchors
            .cmp(&a.0.anchors)
            .then(b.1.total_cmp(&a.1))
            .then_with(|| a.0.path.cmp(&b.0.path))
    });
    Ok(out.into_iter().take(limit).map(|(p, _)| p).collect())
}

/// The `(page_path, repo, path)` of every unexpired durable page anchored to
/// one of `files`, once per pair, sorted.
///
/// # Errors
///
/// Returns the `SQLite` error.
pub fn anchored_files(
    conn: &Connection,
    files: &[(String, String)],
) -> rusqlite::Result<Vec<(String, String, String)>> {
    matching_files(conn, files, false)
}

pub(crate) fn suggested_files(
    conn: &Connection,
    files: &[(String, String)],
) -> rusqlite::Result<Vec<(String, String, String)>> {
    matching_files(conn, files, true)
}

fn matching_files(
    conn: &Connection,
    files: &[(String, String)],
    paths_only: bool,
) -> rusqlite::Result<Vec<(String, String, String)>> {
    let wanted: BTreeSet<&(String, String)> = files.iter().collect();
    let mut stmt = conn.prepare(
        "SELECT DISTINCT a.page_path, a.repo, a.path
           FROM page_anchors a JOIN pages p ON p.path = a.page_path
          WHERE a.page_path LIKE ?1
            AND (p.expires_at IS NULL OR p.expires_at > strftime('%Y-%m-%dT%H:%M:%SZ','now'))
            AND (?2 = 0 OR a.symbol IS NULL)
          ORDER BY a.page_path, a.repo, a.path",
    )?;
    let rows = stmt.query_map(params![format!("{MEMORY_DOCS_PREFIX}%"), paths_only], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (page, repo, path) = row?;
        if is_durable_page(&page) && wanted.contains(&(repo.clone(), path.clone())) {
            out.push((page, repo, path));
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "../../../tests/unit/store/memory/anchors.rs"]
mod tests;
