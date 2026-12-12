//! Indexed file evidence for an explicitly selected set of task checkouts.

use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8PathBuf;

use super::GraphDb;
use super::types::Result;

impl GraphDb {
    pub(crate) fn task_checkouts(
        &self,
        roots: &BTreeMap<String, Utf8PathBuf>,
    ) -> Result<BTreeSet<String>> {
        let mut stmt = self.conn().prepare(
            "SELECT r.id, r.root_path
             FROM repos r
             WHERE r.id NOT LIKE '%/%'
                OR EXISTS (SELECT 1 FROM layers l
                           WHERE r.id = l.repo || '/' || l.id AND r.root_path = l.worktree)
             ORDER BY r.id",
        )?;
        let mut indexed = BTreeMap::new();
        for row in stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })? {
            let (id, path) = row?;
            let repo = id.split_once('/').map_or(id.as_str(), |(name, _)| name);
            if roots.get(repo).is_some_and(|root| root.as_str() == path) {
                indexed.entry(repo.to_owned()).or_insert(id);
            }
        }
        let layers: Vec<_> = indexed
            .iter()
            .filter(|(repo, id)| repo != id)
            .map(|(repo, id)| (repo.as_str(), id.as_str()))
            .collect();
        self.configure_session_mode(&layers)?;
        Ok(indexed.into_keys().collect())
    }

    pub(crate) fn task_file_indexed(&self, repo: &str, path: &str) -> Result<bool> {
        Ok(self.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM visible_files WHERE repo = ?1 AND path = ?2)",
            [repo, path],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn task_neighbours(&self, repo: &str, path: &str) -> Result<Vec<(String, String)>> {
        let mut query = self.conn().prepare(
            "WITH target AS (SELECT id FROM visible_files WHERE repo = ?1 AND path = ?2)
             SELECT f.repo, f.path FROM target
             JOIN visible_edges e ON e.file_id = target.id
             JOIN visible_symbols s ON s.id = e.to_symbol_id
             JOIN visible_files f ON f.id = s.file_id AND f.id <> target.id
             UNION
             SELECT f.repo, f.path FROM target
             JOIN visible_symbols s ON s.file_id = target.id
             JOIN visible_edges e ON e.to_symbol_id = s.id
             JOIN visible_files f ON f.id = e.file_id AND f.id <> target.id
             ORDER BY 1, 2",
        )?;
        Ok(query
            .query_map([repo, path], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }
}
