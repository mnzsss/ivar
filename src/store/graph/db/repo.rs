//! Repository and file metadata storage operations.

use rusqlite::{OptionalExtension, params};

use super::GraphDb;
use super::types::{
    CleanAllStats, FileRow, RepoCleanStats, RepoCounts, RepoRow, Result, now_timestamp,
};

impl GraphDb {
    /// Inserts or updates repository metadata.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the insert/upsert statement fails.
    pub fn insert_repo(
        &self,
        id: &str,
        root_path: &str,
        default_branch: &str,
        commit: Option<&str>,
    ) -> Result<()> {
        let now = now_timestamp();
        self.conn.execute(
            "INSERT INTO repos (id, root_path, default_branch, last_indexed_commit, indexed_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
                root_path = excluded.root_path,
                default_branch = excluded.default_branch,
                last_indexed_commit = COALESCE(excluded.last_indexed_commit, repos.last_indexed_commit),
                indexed_at = excluded.indexed_at",
            params![id, root_path, default_branch, commit, now],
        )?;
        Ok(())
    }

    /// Fetches repository metadata by repository ID.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the query fails.
    pub fn get_repo(&self, id: &str) -> Result<Option<RepoRow>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, root_path, default_branch, last_indexed_commit, indexed_at FROM repos WHERE id = ?1",
        )?;
        let result = stmt
            .query_row(params![id], |row| {
                Ok(RepoRow {
                    id: row.get(0)?,
                    root_path: row.get(1)?,
                    default_branch: row.get(2)?,
                    last_indexed_commit: row.get(3)?,
                    indexed_at: row.get(4)?,
                })
            })
            .optional()?;
        Ok(result)
    }
    /// Fetches repository metadata from the `visible_repos` view by repository ID.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the query fails.
    pub fn get_visible_repo(&self, id: &str) -> Result<Option<RepoRow>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, root_path, default_branch, last_indexed_commit FROM visible_repos WHERE id = ?1",
        )?;
        let result = stmt
            .query_row(params![id], |row| {
                Ok(RepoRow {
                    id: row.get(0)?,
                    root_path: row.get(1)?,
                    default_branch: row.get(2)?,
                    last_indexed_commit: row.get(3)?,
                    indexed_at: 0,
                })
            })
            .optional()?;
        Ok(result)
    }

    /// Updates the last indexed commit and timestamp for a repository.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the update statement fails.
    pub fn update_repo_commit(&self, id: &str, commit: &str) -> Result<()> {
        let now = now_timestamp();
        self.conn.execute(
            "UPDATE repos SET last_indexed_commit = ?1, indexed_at = ?2 WHERE id = ?3",
            params![commit, now, id],
        )?;
        Ok(())
    }

    /// Clears the completion marker before changing a repository's index.
    /// # Errors
    ///
    /// Returns a database error if the update fails.
    pub(crate) fn invalidate_repo_commit(&self, id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE repos SET last_indexed_commit = NULL WHERE id = ?1",
            [id],
        )?;
        Ok(())
    }

    /// Counts file rows in a repository's index.
    /// # Errors
    ///
    /// Returns a database error if the count query fails.
    pub(crate) fn repo_file_count(&self, repo: &str) -> Result<usize> {
        Ok(self
            .conn
            .prepare_cached("SELECT COUNT(*) FROM files WHERE repo = ?1")?
            .query_row([repo], |row| row.get(0))?)
    }

    /// Fetches the last indexed commit for a repository, if any.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the query fails.
    pub fn get_repo_last_commit(&self, repo_id: &str) -> Result<Option<String>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT last_indexed_commit FROM repos WHERE id = ?1")?;
        let result = stmt
            .query_row(params![repo_id], |row| row.get::<_, Option<String>>(0))
            .optional()?
            .flatten();
        Ok(result)
    }

    /// Inserts or updates file metadata and returns the row ID.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the insert/upsert statement fails.
    pub fn upsert_file(
        &self,
        repo: &str,
        path: &str,
        hash: &str,
        mtime_ns: i64,
        size_bytes: i64,
    ) -> Result<i64> {
        let now = now_timestamp();
        let mut stmt = self.conn.prepare_cached(
            "INSERT INTO files (repo, path, content_hash, mtime_ns, size_bytes, indexed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(repo, path) DO UPDATE SET
                content_hash = excluded.content_hash,
                mtime_ns = excluded.mtime_ns,
                size_bytes = excluded.size_bytes,
                indexed_at = excluded.indexed_at
             RETURNING id",
        )?;
        let id: i64 = stmt.query_row(
            params![repo, path, hash, mtime_ns, size_bytes, now],
            |row| row.get(0),
        )?;
        Ok(id)
    }

    /// Fetches file metadata by repo and path.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the query fails.
    pub fn get_file(&self, repo: &str, path: &str) -> Result<Option<FileRow>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, repo, path, content_hash, mtime_ns, size_bytes, content_truncated, indexed_at FROM files WHERE repo = ?1 AND path = ?2",
        )?;
        let result = stmt
            .query_row(params![repo, path], |row| {
                Ok(FileRow {
                    id: row.get(0)?,
                    repo: row.get(1)?,
                    path: row.get(2)?,
                    content_hash: row.get(3)?,
                    mtime_ns: row.get(4)?,
                    size_bytes: row.get(5)?,
                    content_truncated: row.get::<_, i64>(6)? != 0,
                    indexed_at: row.get(7)?,
                })
            })
            .optional()?;
        Ok(result)
    }

    /// Content hash of the file the current session sees, layer row first.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the query fails.
    pub fn get_visible_file_hash(&self, repo: &str, path: &str) -> Result<Option<String>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT content_hash FROM visible_files WHERE repo = ?1 AND path = ?2",
        )?;
        Ok(stmt
            .query_row(params![repo, path], |row| row.get(0))
            .optional()?)
    }

    /// Fetches all indexed files for a repository.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the query fails.
    pub fn get_files_for_repo(&self, repo: &str) -> Result<Vec<FileRow>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, repo, path, content_hash, mtime_ns, size_bytes, content_truncated, indexed_at FROM files WHERE repo = ?1 ORDER BY path ASC",
        )?;
        let rows = stmt.query_map(params![repo], |row| {
            Ok(FileRow {
                id: row.get(0)?,
                repo: row.get(1)?,
                path: row.get(2)?,
                content_hash: row.get(3)?,
                mtime_ns: row.get(4)?,
                size_bytes: row.get(5)?,
                content_truncated: row.get::<_, i64>(6)? != 0,
                indexed_at: row.get(7)?,
            })
        })?;
        let mut files = Vec::new();
        for r in rows {
            files.push(r?);
        }
        Ok(files)
    }

    /// Every base repository row: ids never contain `/`, which the base views
    /// reserve for feature layers.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the query fails.
    pub fn list_base_repos(&self) -> Result<Vec<RepoRow>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, root_path, default_branch, last_indexed_commit, indexed_at
             FROM repos WHERE id NOT LIKE '%/%' ORDER BY id",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(RepoRow {
                    id: row.get(0)?,
                    root_path: row.get(1)?,
                    default_branch: row.get(2)?,
                    last_indexed_commit: row.get(3)?,
                    indexed_at: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Deletes every file of `repo` whose path is `prefix` itself or lies under
    /// `prefix/`, returning how many rows went.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the delete fails.
    pub fn delete_files_under(&self, repo: &str, prefix: &str) -> Result<usize> {
        let dir = prefix.trim_end_matches('/');
        let pattern = super::under_dir_like(dir);
        let removed = self.conn.execute(
            "DELETE FROM files WHERE repo = ?1 AND (path = ?2 OR path LIKE ?3 ESCAPE '\\')",
            params![repo, dir, pattern],
        )?;
        Ok(removed)
    }

    /// Deletes a file record by repo and path. Cascades to symbols and edges.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the delete statement fails.
    pub fn delete_file(&self, repo: &str, path: &str) -> Result<()> {
        let file_id: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM files WHERE repo = ?1 AND path = ?2",
                params![repo, path],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(id) = file_id {
            self.conn
                .execute("DELETE FROM file_content_fts WHERE rowid = ?1", params![id])?;
        }
        self.conn.execute(
            "DELETE FROM files WHERE repo = ?1 AND path = ?2",
            params![repo, path],
        )?;
        Ok(())
    }

    /// Deletes a file record and its associated data (same as delete_file due to foreign keys).
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the underlying delete fails.
    pub fn delete_file_cascade(&self, repo: &str, path: &str) -> Result<()> {
        self.delete_file(repo, path)
    }

    /// Deletes all files for a given repository.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the delete statement fails.
    pub fn delete_files_for_repo(&self, repo: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM files WHERE repo = ?1", params![repo])?;
        Ok(())
    }

    /// Alias for deleting all files for a given repository.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if the underlying delete fails.
    pub fn delete_repo_files(&self, repo: &str) -> Result<()> {
        self.delete_files_for_repo(repo)
    }

    /// Counts the files, symbols and edges stored for `repo`; all zero when it is not indexed.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if any count query fails.
    pub fn repo_counts(&self, repo: &str) -> Result<RepoCounts> {
        let count = |table: &str| -> Result<usize> {
            Ok(self.conn.query_row(
                &format!("SELECT COUNT(*) FROM {table} WHERE repo = ?1"),
                params![repo],
                |r| r.get(0),
            )?)
        };
        Ok(RepoCounts {
            files: self.repo_file_count(repo)?,
            symbols: count("symbols")?,
            edges: count("edges")?,
        })
    }

    /// Deletes a repository and all associated files, symbols, and edges (via foreign key cascades).
    /// Returns the counts of removed items, or None if the repository was not found.
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if any of the lookup queries or the final delete fails.
    pub fn delete_repo(&self, repo: &str) -> Result<Option<RepoCleanStats>> {
        let exists: bool = self.conn.query_row(
            "SELECT COUNT(*) > 0 FROM repos WHERE id = ?1",
            params![repo],
            |r| r.get(0),
        )?;
        if !exists {
            return Ok(None);
        }

        let counts = self.repo_counts(repo)?;

        // Deleting from repos cascades to files, symbols, edges; symbols_ad cleans symbols_fts
        self.conn
            .execute("DELETE FROM repos WHERE id = ?1", params![repo])?;

        Ok(Some(RepoCleanStats {
            repo: repo.to_owned(),
            files_removed: counts.files,
            symbols_removed: counts.symbols,
            edges_removed: counts.edges,
        }))
    }

    /// Cleans all data from the graph database (repos, files, symbols, edges,
    /// usage, misses).
    ///
    /// # Errors
    ///
    /// Returns [`GraphDbError`] if any of the count queries or the batch delete fails.
    pub fn clean_all(&self) -> Result<CleanAllStats> {
        let repos_count: usize = self
            .conn
            .query_row("SELECT COUNT(*) FROM repos", [], |r| r.get(0))?;
        let files_count: usize = self
            .conn
            .query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0))?;
        let symbols_count: usize =
            self.conn
                .query_row("SELECT COUNT(*) FROM symbols", [], |r| r.get(0))?;
        let edges_count: usize = self
            .conn
            .query_row("SELECT COUNT(*) FROM edges", [], |r| r.get(0))?;
        let usage_count: usize = self
            .conn
            .query_row("SELECT COUNT(*) FROM usage", [], |r| r.get(0))?;

        self.conn.execute_batch(
            "DELETE FROM repos;
             DELETE FROM files;
             DELETE FROM symbols;
             DELETE FROM edges;
             DELETE FROM usage;
             DELETE FROM graph_misses;",
        )?;

        Ok(CleanAllStats {
            repos_removed: repos_count,
            files_removed: files_count,
            symbols_removed: symbols_count,
            edges_removed: edges_count,
            usage_removed: usage_count,
        })
    }
}
