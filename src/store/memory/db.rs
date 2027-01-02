//! Opening, inspecting and repairing `.ivar/memory.db`.

use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};

use super::schema::{
    APPLICATION_ID, MEMORY_OBJECTS, MEMORY_SCHEMA_VERSION, RETIRED_OBJECTS, migrate,
};

/// Why a hall memory database could not be opened or inspected.
#[derive(Debug, thiserror::Error)]
pub enum MemoryDbError {
    /// The underlying `SQLite` call failed.
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    /// The file was written by a newer ivar; it is left untouched.
    #[error("memory database schema {found} is newer than this ivar supports ({supported})")]
    NewerSchema {
        /// Schema version stored in the file.
        found: i64,
        /// Newest schema version this binary knows.
        supported: i64,
    },
    /// The file is not a hall memory database (for example the legacy graph).
    #[error("not a hall memory database (application_id {found:#x})")]
    ForeignApplication {
        /// `PRAGMA application_id` found in the file.
        found: i32,
    },
}

/// A read-only look at a memory database's header and schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryInspection {
    /// `PRAGMA application_id` of the file.
    pub application_id: i32,
    /// Schema version recorded in `memory_schema`.
    pub schema_version: i64,
    /// Whether the file holds objects the memory schema does not own.
    pub polluted: bool,
}

/// An open, migrated hall memory database.
#[derive(Debug)]
pub struct MemoryDb {
    conn: Connection,
}

/// Opens an existing `memory.db` without ever creating or writing it.
///
/// # Errors
///
/// Returns the `SQLite` error when the file is missing or unreadable.
pub fn open_read_only(path: &Path) -> rusqlite::Result<Connection> {
    Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
}

/// The first schema with the `handoffs` and `messages` tables.
const COORDINATION_SCHEMA_VERSION: i64 = 5;

/// Opens an existing `memory.db` read-only for its handoff and message
/// queues: `None` when the file is absent or predates them, since a read
/// never migrates.
///
/// # Errors
///
/// Returns the `SQLite` error when the file exists but cannot be read.
pub fn open_coordination_read_only(path: &Path) -> rusqlite::Result<Option<Connection>> {
    if !path.exists() {
        return Ok(None);
    }
    let conn = open_read_only(path)?;
    Ok((stored_version(&conn)? >= COORDINATION_SCHEMA_VERSION).then_some(conn))
}

/// Opens `path` read-only and reads it once, without leaving a file behind.
///
/// A reader of a WAL database needs its `-shm` file, and creates it, with an
/// empty `-wal`, when it is absent; in a directory that cannot be written it
/// cannot, and the read fails. So a database nothing has open (no `-shm`, no
/// hot `-journal`, nothing in the `-wal`) is read with an `immutable` open,
/// which takes no lock and creates no file. An immutable open never reads the
/// `-wal` file, so it is only used when that holds nothing: a database with
/// writes still in its `-wal` is opened normally, and where that fails keeps
/// the first error instead of reading a stale file.
pub(crate) fn open_for_reading(path: &Path) -> rusqlite::Result<Connection> {
    let sidecar = |suffix: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        std::fs::metadata(name).ok()
    };
    let wal_has_content = sidecar("-wal").is_some_and(|meta| meta.len() > 0);
    let nothing_open =
        sidecar("-shm").is_none() && sidecar("-journal").is_none() && !wal_has_content;
    if nothing_open && let Ok(conn) = open_immutable(path) {
        return Ok(conn);
    }
    let first = match open_read_only(path).and_then(|conn| application_id(&conn).map(|_| conn)) {
        Ok(conn) => return Ok(conn),
        Err(error) => error,
    };
    if wal_has_content {
        return Err(first);
    }
    open_immutable(path).map_err(|_| first)
}

fn open_immutable(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(
        immutable_uri(path),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    application_id(&conn).map(|_| conn)
}

/// `file:<path>?immutable=1`, with every byte a URI cannot carry as is
/// percent-encoded.
fn immutable_uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt as _;
    let mut uri = String::from("file:");
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            let _ = write!(uri, "%{byte:02X}");
        }
    }
    uri.push_str("?immutable=1");
    uri
}

/// What [`open_current_read_only`] found.
#[derive(Debug)]
pub enum ReadOnlyOpen {
    /// The schema is the one this binary writes; the connection is read-only.
    Current(Connection),
    /// The file was written by an older ivar and has not been migrated. A read
    /// never migrates it.
    Outdated {
        /// Schema version stored in the file.
        found: i64,
        /// The version a migrated file has.
        current: i64,
    },
}

/// Opens an existing `memory.db` read-only, only when its schema is current.
/// Never creates, migrates or otherwise writes the file, so it works where
/// `.ivar/` is not writable.
///
/// # Errors
///
/// [`MemoryDbError::ForeignApplication`] when the file is not a memory
/// database, [`MemoryDbError::NewerSchema`] when a newer ivar wrote it, and
/// [`MemoryDbError::Sqlite`] when the file is missing or `SQLite` fails.
pub fn open_current_read_only(path: &Path) -> Result<ReadOnlyOpen, MemoryDbError> {
    check_current_read_only(open_for_reading(path)?)
}

/// Opens a current memory database with SQLite locking enabled for concurrent writers.
/// SQLite may need access to create or update WAL sidecars.
pub(crate) fn open_current_read_only_locked(path: &Path) -> Result<ReadOnlyOpen, MemoryDbError> {
    check_current_read_only(open_read_only(path)?)
}

/// Opens a current memory database without locking or consulting sidecars.
pub(crate) fn open_current_immutable(path: &Path) -> Result<ReadOnlyOpen, MemoryDbError> {
    check_current_read_only(open_immutable(path)?)
}

fn check_current_read_only(conn: Connection) -> Result<ReadOnlyOpen, MemoryDbError> {
    let application_id = application_id(&conn)?;
    if application_id != APPLICATION_ID {
        return Err(MemoryDbError::ForeignApplication {
            found: application_id,
        });
    }
    let found = stored_version(&conn)?;
    if found > MEMORY_SCHEMA_VERSION {
        return Err(MemoryDbError::NewerSchema {
            found,
            supported: MEMORY_SCHEMA_VERSION,
        });
    }
    if found < MEMORY_SCHEMA_VERSION {
        return Ok(ReadOnlyOpen::Outdated {
            found,
            current: MEMORY_SCHEMA_VERSION,
        });
    }
    Ok(ReadOnlyOpen::Current(conn))
}

/// The first schema with the `script_approvals` table.
const APPROVALS_SCHEMA_VERSION: i64 = 8;

/// Opens an existing `memory.db` read-only for its script approvals: `None`
/// when the file is absent or predates them, since a read never migrates.
///
/// # Errors
///
/// Returns the `SQLite` error when the file exists but cannot be read.
pub fn open_approvals_read_only(path: &Path) -> rusqlite::Result<Option<Connection>> {
    if !path.exists() {
        return Ok(None);
    }
    let conn = open_for_reading(path)?;
    Ok((stored_version(&conn)? >= APPROVALS_SCHEMA_VERSION).then_some(conn))
}

impl MemoryDb {
    /// Opens or creates the memory database at `path`, migrates it to
    /// [`MEMORY_SCHEMA_VERSION`] and drops objects an older ivar left in it.
    ///
    /// # Errors
    ///
    /// [`MemoryDbError::ForeignApplication`] when the file belongs to another
    /// program, [`MemoryDbError::NewerSchema`] when a newer ivar wrote it, and
    /// [`MemoryDbError::Sqlite`] when `SQLite` fails.
    pub fn open(path: &Path) -> Result<Self, MemoryDbError> {
        Self::open_waiting(path, Duration::from_secs(10))
    }

    /// [`Self::open`] that waits at most `wait` for a lock, for callers that
    /// must not hold up another process (a harness hook).
    ///
    /// # Errors
    ///
    /// As [`Self::open`].
    pub fn open_waiting(path: &Path, wait: Duration) -> Result<Self, MemoryDbError> {
        let mut conn = Connection::open(path)?;
        conn.busy_timeout(wait)?;
        // Checked before any pragma, so a file that is not ours (the legacy
        // graph) is never switched to WAL or otherwise written.
        is_fresh(&conn)?;
        crate::store::graph::schema::apply_pragmas(&conn, true)?;
        // Dropping graph tables that reference each other fails under
        // enforced foreign keys, and the pragma is a no-op inside a transaction.
        conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
        let tx = Transaction::new(&mut conn, TransactionBehavior::Immediate)?;
        // Asked again under the write lock: another process may have created the
        // database since the check above.
        let version = if is_fresh(&tx)? {
            tx.execute_batch(&format!("PRAGMA application_id = {APPLICATION_ID};"))?;
            0
        } else {
            let version = stored_version(&tx)?;
            if version > MEMORY_SCHEMA_VERSION {
                return Err(MemoryDbError::NewerSchema {
                    found: version,
                    supported: MEMORY_SCHEMA_VERSION,
                });
            }
            drop_foreign_objects(&tx)?;
            version
        };
        migrate(&tx, version)?;
        tx.commit()?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        Ok(Self { conn })
    }

    /// Rebuilds every FTS5 index and verifies each, in one transaction, then
    /// returns every row of `PRAGMA quick_check` (`["ok"]` when sound).
    ///
    /// # Errors
    ///
    /// The `SQLite` error when a rebuild or an FTS5 `integrity-check` fails;
    /// the transaction rolls back and nothing is changed then. The
    /// `integrity-check` of an external-content table also compares the index
    /// with its content table, so rows and index that disagree fail here too.
    /// The rebuild is committed before `quick_check` runs: when that still
    /// reports damage, the rebuilt indexes stay and the rows say what remains.
    pub fn rebuild_fts(&mut self) -> rusqlite::Result<Vec<String>> {
        let tx = self.conn.transaction()?;
        for table in crate::store::memory::schema::FTS_TABLES {
            tx.execute(
                &format!("INSERT INTO {table}({table}) VALUES('rebuild')"),
                [],
            )?;
            tx.execute(
                &format!("INSERT INTO {table}({table}) VALUES('integrity-check')"),
                [],
            )?;
        }
        tx.commit()?;
        let mut stmt = self.conn.prepare("PRAGMA quick_check")?;
        stmt.query_map([], |row| row.get(0))?.collect()
    }

    /// Reads the header and schema of the memory database at `path` without
    /// writing to it.
    ///
    /// # Errors
    ///
    /// [`MemoryDbError::ForeignApplication`] when the file is not a memory
    /// database, and [`MemoryDbError::Sqlite`] when `SQLite` fails.
    pub fn inspect(path: &Path) -> Result<MemoryInspection, MemoryDbError> {
        let conn = open_for_reading(path)?;
        Self::inspect_connection(&conn)
    }

    pub(crate) fn inspect_connection(conn: &Connection) -> Result<MemoryInspection, MemoryDbError> {
        let application_id = application_id(conn)?;
        if application_id != APPLICATION_ID {
            return Err(MemoryDbError::ForeignApplication {
                found: application_id,
            });
        }
        Ok(MemoryInspection {
            application_id,
            schema_version: stored_version(conn)?,
            polluted: !foreign_objects(conn)?.is_empty(),
        })
    }

    /// The schema version recorded in `memory_schema`.
    ///
    /// # Errors
    ///
    /// [`MemoryDbError::Sqlite`] when the query fails.
    pub fn schema_version(&self) -> Result<i64, MemoryDbError> {
        Ok(stored_version(&self.conn)?)
    }

    /// Closes the connection, reporting the error `Drop` would swallow.
    ///
    /// # Errors
    ///
    /// [`MemoryDbError::Sqlite`] when `SQLite` cannot close the database.
    pub(crate) fn close(self) -> Result<(), MemoryDbError> {
        self.conn.close().map_err(|(_, error)| error.into())
    }

    /// The underlying connection.
    #[must_use]
    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    /// The underlying connection, owned.
    #[must_use]
    pub(crate) fn into_conn(self) -> Connection {
        self.conn
    }

    /// The underlying connection, for callers that open a transaction.
    pub(crate) fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }
}

fn application_id(conn: &Connection) -> rusqlite::Result<i32> {
    conn.query_row("PRAGMA application_id", [], |row| row.get(0))
}

/// Whether the file is empty and the caller must create the schema in it.
/// Refuses a file that another program wrote.
fn is_fresh(conn: &Connection) -> Result<bool, MemoryDbError> {
    match application_id(conn)? {
        APPLICATION_ID => Ok(false),
        0 if foreign_objects(conn)?.is_empty() => Ok(true),
        found => Err(MemoryDbError::ForeignApplication { found }),
    }
}

/// `memory_schema.version`, falling back to `user_version` only while the
/// table does not exist yet.
fn stored_version(conn: &Connection) -> rusqlite::Result<i64> {
    let has_table: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'memory_schema')",
        [],
        |row| row.get(0),
    )?;
    if has_table {
        conn.query_row("SELECT MAX(version) FROM memory_schema", [], |row| {
            row.get(0)
        })
    } else {
        conn.query_row("PRAGMA user_version", [], |row| row.get(0))
    }
}

/// `(type, name, is_virtual)` of every object this schema does not own.
fn foreign_objects(conn: &Connection) -> rusqlite::Result<Vec<(String, String, bool)>> {
    let mut stmt = conn.prepare(
        "SELECT type, name, COALESCE(sql, '') LIKE 'CREATE VIRTUAL TABLE%'
           FROM sqlite_master
          WHERE name NOT LIKE 'sqlite_%'",
    )?;
    let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    let mut foreign = Vec::new();
    for row in rows {
        let (kind, name, is_virtual): (String, String, bool) = row?;
        let name_str = name.as_str();
        if !MEMORY_OBJECTS.contains(&name_str) && !RETIRED_OBJECTS.contains(&name_str) {
            foreign.push((kind, name, is_virtual));
        }
    }
    Ok(foreign)
}

/// Virtual tables go first: dropping one drops its shadow tables, which a
/// plain `DROP TABLE` on a shadow table refuses. The list is re-read
/// afterwards because those shadows (and every index or trigger of a dropped
/// table) are already gone.
fn drop_foreign_objects(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    for (_, name, _) in foreign_objects(tx)?.into_iter().filter(|(_, _, v)| *v) {
        tx.execute_batch(&format!("DROP TABLE IF EXISTS {};", quote(&name)))?;
    }
    for kind in ["trigger", "view", "table", "index"] {
        for (_, name, _) in foreign_objects(tx)?
            .into_iter()
            .filter(|(k, _, _)| k == kind)
        {
            tx.execute_batch(&format!(
                "DROP {} IF EXISTS {};",
                kind.to_uppercase(),
                quote(&name)
            ))?;
        }
    }
    Ok(())
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

#[cfg(test)]
#[path = "../../../tests/unit/store/memory/db.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/store/memory/migrations.rs"]
mod migration_tests;
