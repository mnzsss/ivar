//! Read OmniRouter's local database. Read-only: the file is opened with
//! `mode=ro` and `query_only`, because OmniRouter runs it in WAL mode and
//! owns every write. Only the columns listed in
//! [`crate::domain::context::gateway::REQUIRED`] are selected; account labels,
//! keys and call logs are never read.

use std::collections::BTreeMap;

use camino::Utf8Path;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};

use crate::domain::context::gateway::{self, Dump, GatewaySession, ModelUsage};

/// The outcome of one read. None of them is an error to the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read {
    /// There is no database at the path.
    Missing,
    /// A table or column is missing, or the file is not readable: nothing is imported.
    Gap(Vec<String>),
    Data(Dump),
}

fn columns(conn: &Connection, table: &str) -> Vec<String> {
    // `table` is one of the fixed names in `gateway::REQUIRED`.
    let Ok(mut stmt) = conn.prepare(&format!("PRAGMA table_info({table})")) else {
        return Vec::new();
    };
    stmt.query_map([], |row| row.get::<_, String>(1))
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
}

/// Read the gateway database at `path`.
#[must_use]
pub fn read(path: &Utf8Path) -> Read {
    if !path.is_file() {
        return Read::Missing;
    }
    let unreadable = || Read::Gap(vec!["database".to_owned()]);
    let Ok(conn) = Connection::open_with_flags(
        path.as_std_path(),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return unreadable();
    };
    if conn.execute_batch("PRAGMA query_only = 1").is_err() {
        return unreadable();
    }
    let missing = gateway::gaps(|table| columns(&conn, table));
    if !missing.is_empty() {
        return Read::Gap(missing);
    }
    match dump(&conn) {
        Ok(dump) => Read::Data(dump),
        Err(_) => unreadable(),
    }
}

fn dump(conn: &Connection) -> rusqlite::Result<Dump> {
    // The first column of the newest row: its name is the gateway's to choose.
    let schema_version = conn
        .query_row(
            "SELECT * FROM _omniroute_migrations ORDER BY rowid DESC LIMIT 1",
            [],
            |row| {
                Ok(match row.get_ref(0)? {
                    ValueRef::Integer(n) => Some(n.to_string()),
                    ValueRef::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
                    _ => None,
                })
            },
        )
        .ok()
        .flatten();

    let mut clients: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut stmt = conn.prepare("SELECT id, client FROM agent_sessions")?;
    for row in stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get(1)?)))? {
        let (id, client) = row?;
        clients.insert(id, client);
    }

    let mut sessions: BTreeMap<String, GatewaySession> = BTreeMap::new();
    let mut stmt = conn.prepare(
        "SELECT COALESCE(agent_session_id, ''), COALESCE(provider, ''), COALESCE(model, ''),
                COUNT(*),
                COALESCE(SUM(MAX(COALESCE(tokens_input, 0), 0)), 0),
                COALESCE(SUM(MAX(COALESCE(tokens_output, 0), 0)), 0),
                COALESCE(SUM(MAX(COALESCE(tokens_cache_read, 0), 0)), 0),
                COALESCE(SUM(MAX(COALESCE(tokens_cache_creation, 0), 0)), 0),
                MAX(timestamp)
         FROM usage_history
         GROUP BY 1, 2, 3
         ORDER BY 1, 2, 3",
    )?;
    let rows = stmt.query_map([], |row| {
        let id: String = row.get(0)?;
        Ok((
            id,
            ModelUsage {
                provider: row.get(1)?,
                model: row.get(2)?,
                requests: row.get(3)?,
                input: row.get(4)?,
                output: row.get(5)?,
                cache_read: row.get(6)?,
                cache_write: row.get(7)?,
                at: row.get(8)?,
            },
        ))
    })?;
    for row in rows {
        let (id, usage) = row?;
        let id = if id.is_empty() {
            gateway::UNASSIGNED.to_owned()
        } else {
            id
        };
        let client = clients.get(&id).cloned().flatten();
        sessions
            .entry(id.clone())
            .or_insert_with(|| GatewaySession {
                id,
                client,
                models: Vec::new(),
            })
            .models
            .push(usage);
    }
    Ok(Dump {
        schema_version,
        sessions: sessions.into_values().collect(),
    })
}
