//! Schema of `.ivar/memory.db`.

use rusqlite::Transaction;

use super::{context, fingerprints};

/// `PRAGMA application_id` of a hall memory database: ASCII `ivm1`.
pub const APPLICATION_ID: i32 = 0x6976_6d31;

/// The memory schema this binary migrates to.
pub const MEMORY_SCHEMA_VERSION: i64 = 15;

/// Every schema object a memory database up to [`MEMORY_SCHEMA_VERSION`]
/// owns. Anything else in the file was put there by another program.
pub(crate) const MEMORY_OBJECTS: &[&str] = &[
    "memory_schema",
    OBSERVATIONS_TABLE,
    "observations_session",
    "observations_source_event",
    "observations_time",
    "observations_no_update",
    "pages",
    "pages_kind",
    "pages_fts",
    "pages_fts_data",
    "pages_fts_idx",
    "pages_fts_content",
    "pages_fts_docsize",
    "pages_fts_config",
    "page_links",
    "page_links_from",
    "page_links_to",
    "observations_fts",
    "observations_fts_data",
    "observations_fts_idx",
    "observations_fts_docsize",
    "observations_fts_config",
    "observations_fts_insert",
    "observations_fts_delete",
    "page_anchors",
    "page_anchors_page",
    "page_anchors_target",
    "page_anchors_symbol",
    "memory_usage",
    "memory_usage_session_ts",
    "memory_misses",
    "memory_misses_session_ts",
    "handoffs",
    "handoffs_state_queue",
    "handoffs_owner",
    "messages",
    "messages_state_queue",
    "messages_sender",
    "request_fingerprints",
    "request_fingerprints_day",
    "request_fingerprints_observation",
    "request_fingerprints_fts",
    "request_fingerprints_fts_data",
    "request_fingerprints_fts_idx",
    "request_fingerprints_fts_docsize",
    "request_fingerprints_fts_config",
    "request_fingerprints_fts_insert",
    "request_fingerprints_fts_delete",
    "automation_decisions",
    "automation_decision_texts",
    "automation_decision_texts_normalized",
    "script_approvals",
    "context_snapshots",
    "context_snapshots_session",
    "context_sources",
    "context_sources_hash",
    "context_snapshot_links",
    "context_session_totals",
    "context_requests",
    "context_loads",
    "findings_runs",
    "findings_history",
    "findings_history_code",
    "context_task_attempts",
    "context_task_attempts_agent",
];

/// Objects a migration reads and drops. Without this list, opening a database
/// would drop them as foreign before the migration copied their rows.
pub(crate) const RETIRED_OBJECTS: &[&str] =
    &["context_snapshot_sources", "context_snapshot_sources_hash"];

pub(crate) const OBSERVATIONS_TABLE: &str = "observations";

// The version lives in a table, not only in `user_version`: an ivar older than
// the split opens this file as its graph and overwrites `user_version` with the
// graph's version, and the repair needs the real one back.
pub(crate) const MIGRATION_V1: &str = "
CREATE TABLE memory_schema (version INTEGER NOT NULL);
INSERT INTO memory_schema (version) VALUES (1);
";

// DELETE stays allowed: the retention sweep removes expired observations.
pub(crate) const MIGRATION_V2: &str = "
CREATE TABLE observations (
    id                INTEGER PRIMARY KEY,
    event_id          TEXT NOT NULL UNIQUE,
    source_event      TEXT NOT NULL,
    extension         TEXT NOT NULL DEFAULT 'ivar',
    occurred_at       TEXT NOT NULL,
    session_id        TEXT NOT NULL DEFAULT '',
    native_session_id TEXT NOT NULL,
    provider          TEXT NOT NULL,
    ivar_version      TEXT NOT NULL,
    feature           TEXT NOT NULL DEFAULT '',
    parent_feature    TEXT NOT NULL DEFAULT '',
    repo              TEXT NOT NULL DEFAULT '',
    origin            TEXT NOT NULL DEFAULT '',
    importance        INTEGER NOT NULL,
    attempt_id        TEXT NOT NULL DEFAULT '',
    body              TEXT NOT NULL
);
CREATE INDEX observations_session ON observations (session_id, native_session_id, occurred_at);
CREATE INDEX observations_source_event ON observations (source_event, occurred_at);
CREATE INDEX observations_time ON observations (occurred_at);
CREATE TRIGGER observations_no_update BEFORE UPDATE ON observations
BEGIN SELECT RAISE(ABORT, 'observations are append-only'); END;
";

pub(crate) const MIGRATION_V3: &str = "
CREATE TABLE pages (
    id           INTEGER PRIMARY KEY,
    path         TEXT NOT NULL UNIQUE,
    kind         TEXT NOT NULL,
    tier         TEXT NOT NULL,
    title        TEXT NOT NULL,
    tags         TEXT NOT NULL DEFAULT '[]',
    pinned       INTEGER NOT NULL DEFAULT 0,
    expires_at   TEXT,
    size         INTEGER NOT NULL,
    mtime_ns     INTEGER NOT NULL,
    content_hash TEXT NOT NULL,
    indexed_at   TEXT NOT NULL
);
CREATE INDEX pages_kind ON pages (kind);
CREATE VIRTUAL TABLE pages_fts USING fts5(title, tags, body, tokenize = 'unicode61 remove_diacritics 2');
CREATE TABLE page_links (
    from_path     TEXT NOT NULL,
    to_path       TEXT,
    source        TEXT NOT NULL,
    relation_type TEXT NOT NULL DEFAULT '',
    target_text   TEXT NOT NULL
);
CREATE INDEX page_links_from ON page_links (from_path);
CREATE INDEX page_links_to ON page_links (to_path);
CREATE VIRTUAL TABLE observations_fts USING fts5(source_event, body, content = 'observations', content_rowid = 'id');
CREATE TRIGGER observations_fts_insert AFTER INSERT ON observations BEGIN
    INSERT INTO observations_fts (rowid, source_event, body) VALUES (new.id, new.source_event, new.body);
END;
CREATE TRIGGER observations_fts_delete AFTER DELETE ON observations BEGIN
    INSERT INTO observations_fts (observations_fts, rowid, source_event, body)
    VALUES ('delete', old.id, old.source_event, old.body);
END;
INSERT INTO observations_fts (observations_fts) VALUES ('rebuild');
";

/// The FTS5 tables of the memory schema; all are derived indexes that the
/// FTS5 `rebuild` command recreates.
pub const FTS_TABLES: [&str; 3] = ["pages_fts", "observations_fts", "request_fingerprints_fts"];

pub(crate) const MIGRATION_V4: &str = "
ALTER TABLE pages ADD COLUMN anchors_pending INTEGER NOT NULL DEFAULT 0;
CREATE TABLE page_anchors (
    page_path TEXT NOT NULL,
    repo      TEXT NOT NULL,
    path      TEXT NOT NULL,
    symbol    TEXT
);
CREATE INDEX page_anchors_page ON page_anchors (page_path);
CREATE INDEX page_anchors_target ON page_anchors (repo, path);
CREATE INDEX page_anchors_symbol ON page_anchors (symbol) WHERE symbol IS NOT NULL;
CREATE TABLE memory_usage (
    id                INTEGER PRIMARY KEY,
    ts                INTEGER NOT NULL,
    source            TEXT NOT NULL,
    session           TEXT,
    query             TEXT,
    filters           TEXT NOT NULL DEFAULT '{}',
    page_count        INTEGER NOT NULL DEFAULT 0,
    observation_count INTEGER NOT NULL DEFAULT 0,
    duration_ms       INTEGER NOT NULL DEFAULT 0,
    error             INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX memory_usage_session_ts ON memory_usage (session, ts);
CREATE TABLE memory_misses (
    id       INTEGER PRIMARY KEY,
    ts       INTEGER NOT NULL,
    session  TEXT,
    kind     TEXT NOT NULL,
    query    TEXT,
    filters  TEXT,
    pattern  TEXT,
    usage_id INTEGER,
    fallback INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX memory_misses_session_ts ON memory_misses (session, ts);
";

// Coordination rows are primary data: no reindex rebuilds them. The sweep prunes
// terminal rows after 30 days, and `ivar memory clean` removes the whole file.
// `queue` is a feature name, or '' for the hall queue.
pub(crate) const MIGRATION_V5: &str = "
CREATE TABLE handoffs (
    id             TEXT PRIMARY KEY,
    queue          TEXT NOT NULL,
    to_kind        TEXT NOT NULL DEFAULT '',
    to_value       TEXT NOT NULL DEFAULT '',
    owner_key      TEXT NOT NULL,
    owner_provider TEXT NOT NULL,
    summary        TEXT NOT NULL,
    pending_tasks  TEXT NOT NULL DEFAULT '[]',
    open_decisions TEXT NOT NULL DEFAULT '[]',
    modified_files TEXT NOT NULL DEFAULT '[]',
    state          TEXT NOT NULL DEFAULT 'open',
    created_at     INTEGER NOT NULL,
    expires_at     INTEGER NOT NULL,
    accepted_by    TEXT,
    accepted_at    INTEGER,
    closed_at      INTEGER
);
CREATE INDEX handoffs_state_queue ON handoffs (state, queue, expires_at);
CREATE INDEX handoffs_owner ON handoffs (owner_key);
CREATE TABLE messages (
    id              TEXT PRIMARY KEY,
    queue           TEXT NOT NULL,
    to_kind         TEXT NOT NULL DEFAULT '',
    to_value        TEXT NOT NULL DEFAULT '',
    sender_key      TEXT NOT NULL,
    sender_provider TEXT NOT NULL,
    subject         TEXT,
    body            TEXT NOT NULL,
    state           TEXT NOT NULL DEFAULT 'pending',
    created_at      INTEGER NOT NULL,
    expires_at      INTEGER NOT NULL,
    popped_by       TEXT,
    popped_at       INTEGER,
    closed_at       INTEGER
);
CREATE INDEX messages_state_queue ON messages (state, queue, expires_at);
CREATE INDEX messages_sender ON messages (sender_key);
";

// A fingerprint outlives its observation: the sweep keeps it 90 days against 30
// for `session.*` observations, so `observation_id` is a plain column, not a
// foreign key, and is not unique (a rowid freed by the sweep can come back).
// `day` is the UTC date of the prompt. The rows are written by the drain and,
// for the prompts already stored, by `backfill_fingerprints` right after this
// script.
pub(crate) const MIGRATION_V6: &str = "
CREATE TABLE request_fingerprints (
    id             INTEGER PRIMARY KEY,
    observation_id INTEGER NOT NULL,
    session_id     TEXT NOT NULL DEFAULT '',
    feature        TEXT NOT NULL DEFAULT '',
    day            TEXT NOT NULL,
    normalized     TEXT NOT NULL,
    created_at     TEXT NOT NULL
);
CREATE INDEX request_fingerprints_day ON request_fingerprints (day);
CREATE INDEX request_fingerprints_observation ON request_fingerprints (observation_id);
CREATE VIRTUAL TABLE request_fingerprints_fts USING fts5(normalized, content = 'request_fingerprints', content_rowid = 'id');
CREATE TRIGGER request_fingerprints_fts_insert AFTER INSERT ON request_fingerprints BEGIN
    INSERT INTO request_fingerprints_fts (rowid, normalized) VALUES (new.id, new.normalized);
END;
CREATE TRIGGER request_fingerprints_fts_delete AFTER DELETE ON request_fingerprints BEGIN
    INSERT INTO request_fingerprints_fts (request_fingerprints_fts, rowid, normalized)
    VALUES ('delete', old.id, old.normalized);
END;
";

// What the human answered to a proposal to automate a recurring request. Personal
// data, not a cache: no reindex rebuilds it, and the sweep only maintains it.
// `until` is the last day a deferral holds, `YYYY-MM-DD`. The CHECKs keep the
// fields of each kind: `form` and `artifact` only on `accepted`, `until` only on
// `deferred`. `automation_decision_texts` is the set of normalized texts the
// decision covers; a decision is deleted with its texts.
pub(crate) const MIGRATION_V7: &str = "
CREATE TABLE automation_decisions (
    id         INTEGER PRIMARY KEY,
    kind       TEXT NOT NULL CHECK (kind IN ('accepted', 'declined', 'deferred')),
    intent     TEXT NOT NULL,
    form       TEXT CHECK (form IN ('script', 'skill', 'agent', 'procedure')),
    artifact   TEXT,
    until      TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    CHECK ((kind = 'accepted') = (form IS NOT NULL AND artifact IS NOT NULL)),
    CHECK ((kind = 'accepted') OR (form IS NULL AND artifact IS NULL)),
    CHECK ((kind = 'deferred') = (until IS NOT NULL))
);
CREATE TABLE automation_decision_texts (
    decision_id INTEGER NOT NULL REFERENCES automation_decisions (id) ON DELETE CASCADE,
    normalized  TEXT NOT NULL,
    PRIMARY KEY (decision_id, normalized)
);
CREATE INDEX automation_decision_texts_normalized ON automation_decision_texts (normalized);
";

// Personal data, written only by `ivar script approve`: no reindex, sweep or
// rebuild touches it. `path` is hall-relative; only the hash is stored, never
// the script's content.
pub(crate) const MIGRATION_V8: &str = "
CREATE TABLE script_approvals (
    path        TEXT PRIMARY KEY,
    sha256      TEXT NOT NULL,
    approved_at TEXT NOT NULL
);
";

// The provider's session id of the prompt, so a prompt typed outside an `ivar`
// session still counts as a session. Rows whose observation is gone keep ''.
pub(crate) const MIGRATION_V9: &str = "
ALTER TABLE request_fingerprints ADD COLUMN native_session_id TEXT NOT NULL DEFAULT '';
UPDATE request_fingerprints
   SET native_session_id = COALESCE(
       (SELECT o.native_session_id FROM observations o
         WHERE o.id = request_fingerprints.observation_id
           AND o.session_id = request_fingerprints.session_id
           AND o.source_event = 'session.prompted' AND o.origin = 'user'), '');
";

// Derived data (ADR 0014): ids, hashes and counts, never content. A snapshot
// with no `name` is the automatic one of a session and is pruned after 30 days.
// The (`hash`, `basis`) index makes the rows double as the token cache.
pub(crate) const MIGRATION_V10: &str = "
CREATE TABLE context_snapshots (
    id           INTEGER PRIMARY KEY,
    name         TEXT UNIQUE,
    session_id   TEXT NOT NULL DEFAULT '',
    created_at   TEXT NOT NULL,
    model        TEXT NOT NULL,
    profile_hash TEXT NOT NULL
);
CREATE UNIQUE INDEX context_snapshots_session ON context_snapshots (session_id) WHERE name IS NULL;
CREATE TABLE context_snapshot_sources (
    snapshot_id INTEGER NOT NULL REFERENCES context_snapshots (id) ON DELETE CASCADE,
    source_id   TEXT NOT NULL,
    part        TEXT NOT NULL,
    class       TEXT NOT NULL,
    scope       TEXT NOT NULL,
    hash        TEXT NOT NULL,
    bytes       INTEGER NOT NULL,
    tokens_min  INTEGER NOT NULL,
    tokens_max  INTEGER NOT NULL,
    basis       TEXT NOT NULL,
    counted     INTEGER NOT NULL,
    PRIMARY KEY (snapshot_id, source_id, part)
);
CREATE INDEX context_snapshot_sources_hash ON context_snapshot_sources (hash, basis);
";

// Telemetry imported from harness logs (ADR 0014): counts, ids and model names,
// never content. NULL means a harness did not report it. Rows are replaced when
// a log is imported again and pruned 30 days after the import.
pub(crate) const MIGRATION_V11: &str = "
CREATE TABLE context_session_totals (
    harness           TEXT NOT NULL,
    native_session_id TEXT NOT NULL,
    session_id        TEXT NOT NULL DEFAULT '',
    harness_version   TEXT,
    host              TEXT,
    requests          INTEGER NOT NULL,
    input             INTEGER NOT NULL,
    cache_read        INTEGER,
    cache_write       INTEGER,
    output            INTEGER NOT NULL,
    tool_calls        INTEGER,
    cost_usd          REAL,
    cost_source       TEXT NOT NULL,
    pricing_version   TEXT NOT NULL,
    lost_lines        INTEGER NOT NULL,
    log_fingerprint   TEXT NOT NULL,
    imported_at       TEXT NOT NULL,
    PRIMARY KEY (harness, native_session_id)
);
CREATE TABLE context_requests (
    harness           TEXT NOT NULL,
    native_session_id TEXT NOT NULL,
    agent_id          TEXT NOT NULL,
    request_id        TEXT NOT NULL,
    model             TEXT,
    at                TEXT,
    input             INTEGER NOT NULL,
    cache_read        INTEGER,
    cache_write       INTEGER,
    output            INTEGER NOT NULL,
    tool_calls        INTEGER,
    context_window    INTEGER,
    PRIMARY KEY (harness, native_session_id, agent_id, request_id)
);
CREATE TABLE context_loads (
    harness           TEXT NOT NULL,
    native_session_id TEXT NOT NULL,
    agent_id          TEXT NOT NULL,
    source_id         TEXT NOT NULL,
    observability     TEXT NOT NULL,
    tokens_min        INTEGER NOT NULL,
    tokens_max        INTEGER NOT NULL,
    at                TEXT NOT NULL,
    PRIMARY KEY (harness, native_session_id, agent_id, source_id)
);
";

// Findings history (ADR 0014): what each `ivar doctor` run reported, as codes,
// subjects, severities and an evidence hash, never content. Kept 90 days.
pub(crate) const MIGRATION_V12: &str = "
CREATE TABLE findings_runs (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    at            TEXT NOT NULL,
    manifest_hash TEXT NOT NULL,
    ivar_version  TEXT NOT NULL
);
CREATE TABLE findings_history (
    run_id        INTEGER NOT NULL REFERENCES findings_runs(id) ON DELETE CASCADE,
    code          TEXT NOT NULL,
    subject       TEXT NOT NULL,
    evidence_hash TEXT NOT NULL,
    severity      TEXT NOT NULL,
    PRIMARY KEY (run_id, code, subject, evidence_hash)
);
CREATE INDEX findings_history_code ON findings_history (code);
";

// Which harness subagents ran a task (ADR 0014): ids only. `task` is
// `<feature>/<task>`; `attempt` counts from 1, so the first row is the task's
// own agent and every later one a retry. Kept until `ivar context forget`.
pub(crate) const MIGRATION_V13: &str = "
CREATE TABLE context_task_attempts (
    task     TEXT NOT NULL,
    attempt  INTEGER NOT NULL,
    agent_id TEXT NOT NULL,
    bound_at TEXT NOT NULL,
    PRIMARY KEY (task, attempt),
    UNIQUE (task, agent_id)
);
CREATE INDEX context_task_attempts_agent ON context_task_attempts (agent_id);
";

// The page index gains English stemming. An FTS5 tokenizer cannot be altered, so the
// table is rebuilt from the rows it already holds; no page file is read.
pub(crate) const MIGRATION_V14: &str = "
CREATE VIRTUAL TABLE pages_fts_porter USING fts5(title, tags, body, tokenize = 'porter unicode61 remove_diacritics 2');
INSERT INTO pages_fts_porter (rowid, title, tags, body) SELECT rowid, title, tags, body FROM pages_fts;
DROP TABLE pages_fts;
ALTER TABLE pages_fts_porter RENAME TO pages_fts;
";

pub(crate) fn migrate(tx: &Transaction<'_>, from: i64) -> rusqlite::Result<()> {
    if from < 1 {
        tx.execute_batch(MIGRATION_V1)?;
    }
    if from < 2 {
        tx.execute_batch(MIGRATION_V2)?;
    }
    if from < 3 {
        tx.execute_batch(MIGRATION_V3)?;
    }
    if from < 4 {
        tx.execute_batch(MIGRATION_V4)?;
    }
    if from < 5 {
        tx.execute_batch(MIGRATION_V5)?;
    }
    if from < 6 {
        tx.execute_batch(MIGRATION_V6)?;
    }
    if from < 7 {
        tx.execute_batch(MIGRATION_V7)?;
    }
    if from < 8 {
        tx.execute_batch(MIGRATION_V8)?;
    }
    if from < 9 {
        tx.execute_batch(MIGRATION_V9)?;
        if from < 6 {
            // The prompts already stored, now that the table has every column.
            fingerprints::backfill(tx)?;
        }
    }
    if from < 10 {
        tx.execute_batch(MIGRATION_V10)?;
    }
    if from < 11 {
        tx.execute_batch(MIGRATION_V11)?;
    }
    if from < 12 {
        tx.execute_batch(MIGRATION_V12)?;
    }
    if from < 13 {
        tx.execute_batch(MIGRATION_V13)?;
    }
    if from < 14 {
        tx.execute_batch(MIGRATION_V14)?;
    }
    if from < 15 {
        tx.execute_batch(context::MIGRATION_V15)?;
    }
    tx.execute(
        "UPDATE memory_schema SET version = ?1",
        [MEMORY_SCHEMA_VERSION],
    )?;
    tx.execute_batch(&format!("PRAGMA user_version = {MEMORY_SCHEMA_VERSION};"))
}
