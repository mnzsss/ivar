//! Layer records, tombstones CRUD, session_layers temp table, and visible_* views.

use super::GraphDb;
use super::types::{Result, now_timestamp};
use crate::domain::graph::LayerStats;
use rusqlite::{Connection, OptionalExtension, params};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerRecord {
    pub id: i64,
    pub feature: String,
    pub repo: String,
    pub worktree: String,
    pub base_commit: String,
    pub head_commit: Option<String>,
    pub fingerprint: Option<String>,
    pub indexed_at: i64,
}

/// A layer the connection mounts over its repo's base rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionLayer {
    pub repo: String,
    pub layer_repo: String,
    pub worktree: String,
}

/// Rows deleted per transaction while forgetting a repo, so a concurrent
/// reader waits for one short write lock at a time, never the whole cascade.
pub const FORGET_BATCH: usize = 2_000;

const SESSION_TABLES: &str = "
    CREATE TEMP TABLE IF NOT EXISTS session_layers (
        repo TEXT PRIMARY KEY,
        layer_repo TEXT NOT NULL UNIQUE
    );
    CREATE TEMP TABLE IF NOT EXISTS hidden_files (id INTEGER PRIMARY KEY);
    CREATE TEMP TABLE IF NOT EXISTS hidden_symbols (id INTEGER PRIMARY KEY);
";

const DROP_VIEWS: &str = "
    DROP VIEW IF EXISTS visible_edges;
    DROP VIEW IF EXISTS visible_symbols;
    DROP VIEW IF EXISTS visible_files;
    DROP VIEW IF EXISTS visible_repos;
";

/// Base views select straight from the tables so every outer predicate keeps
/// its index; base rows never reference layer rows, so nothing needs hiding.
const BASE_VIEWS: &str = "
    CREATE TEMP VIEW visible_repos AS
    SELECT r.id, r.root_path, r.default_branch, r.last_indexed_commit
    FROM repos r WHERE r.id NOT LIKE '%/%';

    CREATE TEMP VIEW visible_files AS
    SELECT f.id, f.repo, f.path, f.content_hash, f.mtime_ns, f.size_bytes, f.content_truncated
    FROM files f WHERE f.repo NOT LIKE '%/%';

    CREATE TEMP VIEW visible_symbols AS
    SELECT s.id, s.file_id, s.repo, s.name, s.kind, s.scope, s.signature, s.docstring, s.start_line, s.start_col, s.end_line, s.end_col, s.is_exported, s.complexity, s.name_words
    FROM symbols s WHERE s.repo NOT LIKE '%/%';

    CREATE TEMP VIEW visible_edges AS
    SELECT e.id, e.repo, e.file_id, e.from_symbol_id, e.to_symbol_id, e.to_name, e.kind, e.provenance, e.line, e.col, e.confidence
    FROM edges e WHERE e.repo NOT LIKE '%/%';
";

/// Session views stay single-table so SQLite flattens them into the outer
/// query; shadowed base rows come from `hidden_files`/`hidden_symbols`,
/// materialised once per session configuration. An edge whose target is in
/// `hidden_symbols` counts as unresolved: queries match it by `to_name`.
const SESSION_VIEWS: &str = "
    CREATE TEMP VIEW visible_repos AS
    SELECT r.id, r.root_path, r.default_branch, r.last_indexed_commit
    FROM repos r
    WHERE r.id NOT LIKE '%/%' AND r.id NOT IN (SELECT repo FROM session_layers)
    UNION ALL
    SELECT sl.repo AS id, r.root_path, r.default_branch, r.last_indexed_commit
    FROM session_layers sl JOIN repos r ON r.id = sl.layer_repo;

    CREATE TEMP VIEW visible_files AS
    SELECT f.id, COALESCE((SELECT sl.repo FROM session_layers sl WHERE sl.layer_repo = f.repo), f.repo) AS repo,
           f.path, f.content_hash, f.mtime_ns, f.size_bytes, f.content_truncated
    FROM files f
    WHERE (f.repo NOT LIKE '%/%' OR f.repo IN (SELECT layer_repo FROM session_layers))
      AND f.id NOT IN (SELECT id FROM hidden_files);

    CREATE TEMP VIEW visible_symbols AS
    SELECT s.id, s.file_id, COALESCE((SELECT sl.repo FROM session_layers sl WHERE sl.layer_repo = s.repo), s.repo) AS repo,
           s.name, s.kind, s.scope, s.signature, s.docstring, s.start_line, s.start_col, s.end_line, s.end_col, s.is_exported, s.complexity, s.name_words
    FROM symbols s
    WHERE (s.repo NOT LIKE '%/%' OR s.repo IN (SELECT layer_repo FROM session_layers))
      AND s.id NOT IN (SELECT id FROM hidden_symbols);

    CREATE TEMP VIEW visible_edges AS
    SELECT e.id, COALESCE((SELECT sl.repo FROM session_layers sl WHERE sl.layer_repo = e.repo), e.repo) AS repo,
           e.file_id, e.from_symbol_id, e.to_symbol_id, e.to_name, e.kind, e.provenance, e.line, e.col, e.confidence
    FROM edges e
    WHERE (e.repo NOT LIKE '%/%' OR e.repo IN (SELECT layer_repo FROM session_layers))
      AND e.file_id NOT IN (SELECT id FROM hidden_files);
";

const HIDE_SHADOWED_ROWS: &str = "
    DELETE FROM hidden_files;
    DELETE FROM hidden_symbols;
    INSERT OR IGNORE INTO hidden_files (id)
    SELECT f.id FROM session_layers sl
    JOIN files lf ON lf.repo = sl.layer_repo
    JOIN files f ON f.repo = sl.repo AND f.path = lf.path;
    INSERT OR IGNORE INTO hidden_files (id)
    SELECT f.id FROM session_layers sl
    JOIN layers l ON l.repo = sl.repo AND sl.layer_repo = sl.repo || '/' || l.id
    JOIN layer_tombstones lt ON lt.layer_id = l.id
    JOIN files f ON f.repo = sl.repo AND f.path = lt.path;
    INSERT INTO hidden_symbols (id)
    SELECT s.id FROM hidden_files h JOIN symbols s ON s.file_id = h.id;
";

#[derive(PartialEq)]
enum ViewMode {
    Base,
    Session,
}

fn install_views(conn: &Connection, mode: &ViewMode) -> Result<()> {
    conn.execute_batch(SESSION_TABLES)?;
    let installed: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_temp_master WHERE type = 'view' AND name = 'visible_files'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let installed_mode = installed.map(|sql| {
        if sql.contains("hidden_files") {
            ViewMode::Session
        } else {
            ViewMode::Base
        }
    });
    if installed_mode.as_ref() == Some(mode) {
        return Ok(());
    }
    conn.execute_batch(DROP_VIEWS)?;
    conn.execute_batch(match mode {
        ViewMode::Base => BASE_VIEWS,
        ViewMode::Session => SESSION_VIEWS,
    })?;
    Ok(())
}

impl GraphDb {
    /// Ensure the base-mode views are installed.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the underlying delete fails.
    pub fn ensure_views_base_mode(&self) -> Result<()> {
        self.clear_session_layers()
    }

    /// Install the session views and record which repo layers over which.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if a statement in the transaction fails.
    pub fn configure_session_mode(&self, layers: &[(&str, &str)]) -> Result<()> {
        install_views(&self.conn, &ViewMode::Session)?;
        self.conn.execute_batch("DELETE FROM session_layers;")?;
        let mut stmt = self.conn.prepare_cached(
            "INSERT INTO session_layers (repo, layer_repo) VALUES (?1, ?2) ON CONFLICT(repo) DO UPDATE SET layer_repo = excluded.layer_repo"
        )?;
        for (repo, layer_repo) in layers {
            stmt.execute(params![repo, layer_repo])?;
        }
        self.conn.execute_batch(HIDE_SHADOWED_ROWS)?;
        Ok(())
    }

    /// The layers the connection currently mounts, ordered by repo.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the query fails.
    pub fn session_layers(&self) -> Result<Vec<SessionLayer>> {
        self.conn.execute_batch(SESSION_TABLES)?;
        let mut stmt = self.conn.prepare_cached(
            "SELECT sl.repo, sl.layer_repo, r.root_path
             FROM session_layers sl JOIN repos r ON r.id = sl.layer_repo
             ORDER BY sl.repo",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(SessionLayer {
                    repo: row.get(0)?,
                    layer_repo: row.get(1)?,
                    worktree: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Clear every session layer and hidden-row record, reverting to base
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the view switch or delete statements fail.
    pub fn clear_session_layers(&self) -> Result<()> {
        install_views(&self.conn, &ViewMode::Base)?;
        self.conn.execute_batch(
            "DELETE FROM session_layers; DELETE FROM hidden_files; DELETE FROM hidden_symbols;",
        )?;
        Ok(())
    }

    /// Create or update a layer record, returning its id.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the insert/upsert statement fails.
    pub fn ensure_layer_record(
        &self,
        feature: &str,
        repo: &str,
        worktree: &str,
        base_commit: &str,
    ) -> Result<i64> {
        let now = now_timestamp();
        let mut stmt = self.conn.prepare_cached(
            "INSERT INTO layers (feature, repo, worktree, base_commit, indexed_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(feature, repo) DO UPDATE SET
                worktree = excluded.worktree,
                base_commit = excluded.base_commit,
                indexed_at = excluded.indexed_at
             RETURNING id",
        )?;
        let id: i64 = stmt
            .query_row(params![feature, repo, worktree, base_commit, now], |row| {
                row.get(0)
            })?;
        Ok(id)
    }

    /// A layer's record, if one exists for `feature`/`repo`.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the query fails.
    pub fn get_layer_record(&self, feature: &str, repo: &str) -> Result<Option<LayerRecord>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, feature, repo, worktree, base_commit, head_commit, fingerprint, indexed_at
             FROM layers WHERE feature = ?1 AND repo = ?2",
        )?;
        let record = stmt
            .query_row(params![feature, repo], |row| {
                Ok(LayerRecord {
                    id: row.get(0)?,
                    feature: row.get(1)?,
                    repo: row.get(2)?,
                    worktree: row.get(3)?,
                    base_commit: row.get(4)?,
                    head_commit: row.get(5)?,
                    fingerprint: row.get(6)?,
                    indexed_at: row.get(7)?,
                })
            })
            .optional()?;
        Ok(record)
    }

    /// Every layer record, ordered by feature then repo.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the query fails.
    pub fn list_layer_records(&self) -> Result<Vec<LayerRecord>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, feature, repo, worktree, base_commit, head_commit, fingerprint, indexed_at
             FROM layers ORDER BY feature, repo",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(LayerRecord {
                    id: row.get(0)?,
                    feature: row.get(1)?,
                    repo: row.get(2)?,
                    worktree: row.get(3)?,
                    base_commit: row.get(4)?,
                    head_commit: row.get(5)?,
                    fingerprint: row.get(6)?,
                    indexed_at: row.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Every path tombstoned for a layer.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the query fails.
    pub fn get_layer_tombstones(&self, layer_id: i64) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT path FROM layer_tombstones WHERE layer_id = ?1 ORDER BY path",
        )?;
        let paths = stmt
            .query_map(params![layer_id], |row| row.get(0))?
            .collect::<std::result::Result<Vec<String>, _>>()?;
        Ok(paths)
    }

    /// Replace a layer's tombstoned paths.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the delete or insert statements fail.
    pub fn set_layer_tombstones(&self, layer_id: i64, paths: &[&str]) -> Result<()> {
        self.conn.execute(
            "DELETE FROM layer_tombstones WHERE layer_id = ?1",
            params![layer_id],
        )?;
        let mut stmt = self
            .conn
            .prepare_cached("INSERT INTO layer_tombstones (layer_id, path) VALUES (?1, ?2)")?;
        for p in paths {
            stmt.execute(params![layer_id, p])?;
        }
        Ok(())
    }

    /// Delete a layer record by id.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the delete statement fails.
    pub fn delete_layer_record(&self, layer_id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM layers WHERE id = ?1", params![layer_id])?;
        Ok(())
    }

    /// Update a layer's fingerprint and head commit.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the update statement fails.
    pub fn update_layer_fingerprint_and_head(
        &self,
        layer_id: i64,
        fingerprint: &str,
        head_commit: Option<&str>,
    ) -> Result<()> {
        let now = now_timestamp();
        self.conn.execute(
            "UPDATE layers SET fingerprint = ?1, head_commit = ?2, indexed_at = ?3 WHERE id = ?4",
            params![fingerprint, head_commit, now, layer_id],
        )?;
        Ok(())
    }

    /// Rename every layer recorded under `old_feature` to `new_feature`.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the update statement fails.
    pub fn rename_feature_layers(&self, old_feature: &str, new_feature: &str) -> Result<usize> {
        let count = self.conn.execute(
            "UPDATE layers SET feature = ?1 WHERE feature = ?2",
            params![new_feature, old_feature],
        )?;
        Ok(count)
    }

    /// Drop every layer recorded for `feature`, returning how many were dropped.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if a lookup or a drop fails.
    pub fn drop_feature_layers(&self, feature: &str) -> Result<usize> {
        let layer_ids: Vec<(i64, String)> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id, repo FROM layers WHERE feature = ?1")?;
            let rows = stmt.query_map([feature], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        for (id, repo) in &layer_ids {
            self.drop_layer(*id, repo)?;
        }
        Ok(layer_ids.len())
    }

    /// Remove a repository and every layer built on it.
    ///
    /// Layer repos go one transaction each: a layer holds only the files the
    /// feature changed, so that transaction is short by construction.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if a lookup, drop, or the final delete fails.
    pub fn forget_repo(&self, repo: &str) -> Result<()> {
        {
            let tx = self.conn.unchecked_transaction()?;
            self.invalidate_repo_commit(repo)?;
            tx.commit()?;
        }

        let layer_ids: Vec<i64> = {
            let mut stmt = self.conn.prepare("SELECT id FROM layers WHERE repo = ?1")?;
            let rows = stmt.query_map([repo], |r| r.get(0))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        for id in layer_ids {
            let tx = self.conn.unchecked_transaction()?;
            self.drop_layer(id, repo)?;
            tx.commit()?;
        }
        loop {
            let tx = self.conn.unchecked_transaction()?;
            let deleted = self.conn.execute(
                "DELETE FROM files WHERE id IN (SELECT id FROM files WHERE repo = ?1 LIMIT ?2)",
                params![repo, FORGET_BATCH],
            )?;
            tx.commit()?;
            if deleted == 0 {
                break;
            }
        }
        let tx = self.conn.unchecked_transaction()?;
        self.delete_repo(repo)?;
        tx.commit()?;
        Ok(())
    }

    fn drop_layer(&self, id: i64, repo: &str) -> Result<()> {
        self.delete_repo(&format!("{repo}/{id}"))?;
        self.conn
            .execute("DELETE FROM layer_tombstones WHERE layer_id = ?1", [id])?;
        self.conn
            .execute("DELETE FROM layers WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Drop every layer for a feature not in `active_features`, returning how many were dropped.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if a layer or feature lookup fails, or a drop fails.
    pub fn gc_stale_layers(&self, active_features: &[&str]) -> Result<usize> {
        let all_features: Vec<String> = {
            let mut stmt = self.conn.prepare("SELECT DISTINCT feature FROM layers")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            let mut feats = Vec::new();
            for item in rows {
                feats.push(item?);
            }
            feats
        };
        let mut dropped = 0;
        for feat in all_features {
            if !active_features.contains(&feat.as_str()) {
                dropped += self.drop_feature_layers(&feat)?;
            }
        }
        Ok(dropped)
    }

    /// Every layer's file-count stats.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the query fails.
    pub fn get_all_layer_stats(&self) -> Result<Vec<LayerStats>> {
        let mut stmt = self.conn.prepare(
            "SELECT l.feature, l.repo, l.base_commit, COUNT(f.id) AS file_count
             FROM layers l
             LEFT JOIN files f ON f.repo = l.repo || '/' || l.id
             GROUP BY l.id
             ORDER BY l.feature, l.repo",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(LayerStats {
                feature: r.get(0)?,
                repo: r.get(1)?,
                base_commit: r.get(2)?,
                file_count: usize::try_from(r.get::<_, i64>(3)?).unwrap_or(usize::MAX),
            })
        })?;
        let mut result = Vec::new();
        for item in rows {
            result.push(item?);
        }
        Ok(result)
    }
}
