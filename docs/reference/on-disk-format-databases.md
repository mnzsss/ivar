# On-disk format: databases

Part of the [on-disk format](on-disk-format.md) contract: the SQLite files under
`.ivar/`, what they hold and who may delete them.

## Graph database (`.ivar/graph.db`)

The codebase graph is stored locally in SQLite at `.ivar/graph.db`. It is derived:
`ivar graph clean` and `ivar graph index` may drop and rebuild any of it, and
writers serialise on `.ivar/graph.lock`. Halls written before the split kept it at
`.ivar/memory.db`; see [Memory database](#memory-database-ivarmemorydb) for how it moves.

Hall paths are stored under the repo id `hall`, with hall-relative file paths.
The id carries no `/` because every base view selects base rows with
`repo NOT LIKE '%/%'`, the convention that marks feature layers. A bare
`ivar graph index` (and `ivar sync`) also drops repos absent from `ivar.json`,
layers of features whose directory is gone, and watch scopes with nothing
behind them, and lists them under `removed` in its outcome.

### Graph schema v10

Schema version 10 introduces the dedicated `file_content_fts` table and `files.content_truncated`
column for full-text search across all tracked UTF-8 text files up to 256 KiB per file.

When migrating from older schema versions to v10, existing indexed repository metadata is invalidated
so that the next `ivar graph index` performs a clean, complete rebuild of all tracked files rather than
serving partial or incomplete text-search results. Active Feature Session layers join through
`visible_files` to ensure layer shadowing and tombstones remain authoritative.

### Graph schema v11

Schema version 11 adds `watch_scopes`, one row per scope the graph watcher keeps fresh:
`base:<repo>` for a default-branch worktree, `layer:<feature>:<repo>` for a feature layer.

| Column | Meaning |
| --- | --- |
| `observed` | Bursts of filesystem events seen for the scope (monotonic) |
| `indexed` | Highest `observed` value whose reindex finished |
| `needs_catchup` | `1` until the leader re-ran the git incremental path for the scope |
| `error` | Last reindex failure, cleared by the next success |
| `updated_at` | Unix seconds of the last change |

A scope is settled when `indexed >= observed`, `needs_catchup = 0` and `error` is null.
Migrating from v10 keeps the existing index.

### Graph schema v12

Schema version 12 keeps memory pages out of the content index. A file of the `hall` repo under
`docs/memory/` keeps its `files` row, so `graph_explore` `paths` still returns it whole, but it has
no `file_content_fts` row. Migrating from v11 deletes those rows; the rest of the index stays.

### Watcher lease (`.ivar/graph-watch.lock`)

Every `ivar graph mcp` process tries a non-blocking exclusive lock on this file on each tool call.
The holder is the leader: it watches the hall and is the only process that reindexes from events.
The file holds the leader's pid. The kernel releases the lock when the leader exits, and the next
tool call from any other server takes over, runs the git catch-up and starts watching.

## Memory database (`.ivar/memory.db`)

The hall's memory lives in its own SQLite file, separate from the graph, because
the graph is derived and disposable and the memory is not. It is one file per hall,
shared by every session, in WAL mode, with writers serialised on `.ivar/memory.lock`.

| Field | Value |
| --- | --- |
| `PRAGMA application_id` | `0x69766d31` (`ivm1`) |
| Schema version | the single row of `memory_schema(version)`, mirrored in `PRAGMA user_version` |
| Current schema | 12 — `memory_schema`, `observations`, `pages`, `page_links`, `page_anchors`, `memory_usage`, `memory_misses`, `handoffs`, `messages`, `request_fingerprints`, `automation_decisions`, `automation_decision_texts`, `script_approvals`, `context_snapshots`, `context_snapshot_sources`, `context_session_totals`, `context_requests`, `context_loads`, `findings_runs`, `findings_history`, search |

### Observations (schema 2)

`observations` holds the session events captured by the provider hooks and the delivery
events the binary records. Rows are appended by draining the [capture spool](on-disk-format.md);
nothing else writes them. Delivery events (`delivery.refused`, `delivery.plan_skipped`, `delivery.pushed`,
`delivery.pr`, `delivery.landed`, `delivery.checks`, `delivery.rebased`,
`delivery.integrated`, `delivery.merged`, `delivery.cleaned`, `delivery.closed`,
`delivery.deleted`) travel through the same spool under the key `delivery`, and so does
`agent_task.concluded`, recorded when a timer-fired run concludes an
[Agent Task](../guides/scheduled-agents.md#agent-tasks). Its body is JSON with `name`, `at`,
`ran_at`, `outcome`, `run_id` and `output_tail`; `attempt_id` is the run id, and `origin` and
`session_id` are empty.

| Column | Meaning |
| --- | --- |
| `id` | integer primary key |
| `event_id` | unique; a replayed spool file inserts nothing twice |
| `source_event` | `session.started`, `session.prompted`, `session.tool`, `session.ended`, one of the twelve `delivery.*` names, or `agent_task.concluded` |
| `extension` | owner of the event, `'ivar'` by default |
| `occurred_at` | RFC 3339 time of the event |
| `session_id` | ivar session id, empty outside a view dir |
| `native_session_id` | the provider's own session id |
| `provider`, `ivar_version` | harness that fired the hook and the binary that recorded it |
| `feature`, `parent_feature`, `repo`, `origin` | context resolved from the working directory, empty when unknown |
| `importance` | integer rank of the event |
| `attempt_id` | execution attempt, empty outside one |
| `body` | sanitised event text |

Indexes: `observations_session (session_id, native_session_id, occurred_at)`,
`observations_source_event (source_event, occurred_at)` and `observations_time (occurred_at)`.
The trigger `observations_no_update` aborts every `UPDATE`, so a row never changes after
it is written. `DELETE` stays allowed: the retention sweep deletes a session's `session.*` rows when its
last observation is older than 30 days, and never deletes `delivery.*`, `memory.*` or
`handoff.*`.

The version lives in a table because an older `ivar` that opens this file runs the
graph migrations on it and overwrites `user_version`. A file whose `memory_schema`
version is newer than the binary is refused and left untouched.

Only `ivar memory clean` deletes it, and only after confirmation. It finishes a
pending legacy move first, and never creates a `memory.db` only to delete it. `ivar graph clean`
(any flag), the graph's reconcile and prune, `ivar repo remove`, `ivar cleanup`
and `ivar feature rename` never touch it.

### Pages and search (schema 3)

Schema 3 adds the index of the [memory pages](on-disk-format-pages.md) and a full-text
index over `observations`. Pages are files and the index is a cache: every row below
can be dropped and rebuilt from disk with `ivar memory reindex`.

| Table | Meaning |
| --- | --- |
| `pages` | one row per indexed page: `path` (unique, relative to the hall), `kind`, `tier`, `title`, `tags` (JSON array), `pinned`, `expires_at`, `size`, `mtime_ns`, `content_hash` (SHA-256) and `indexed_at`. Index `pages_kind (kind)` |
| `pages_fts` | FTS5 over `title`, `tags` and `body` (`unicode61 remove_diacritics 2`), joined to `pages` by `rowid = pages.id`. It stores the body; no other table does |
| `page_links` | one row per link: `from_path`, `to_path` (null when the target does not resolve), `source` (`wikilink`, `markdown` or `relation`), `relation_type` (the declared `type` of a `relations` entry, empty otherwise) and `target_text`. Indexes `page_links_from` and `page_links_to` |
| `observations_fts` | external-content FTS5 over `observations(source_event, body)` with `content_rowid = 'id'`, so the text is not stored twice |

Two triggers keep `observations_fts` in step: `observations_fts_insert` after `INSERT`
and `observations_fts_delete` after `DELETE`, which uses the FTS5 `'delete'` command.
`UPDATE` stays blocked by `observations_no_update`. The migration runs the FTS5
`'rebuild'` command once, so observations that exist when a schema 2 file migrates are
searchable. The page reindex never touches `observations` or its index: observations
cannot be rebuilt from anything.

The incremental reindex compares `size` and `mtime_ns` with the row and, when they
differ, confirms by `content_hash` before rewriting. A pass, incremental or full, is one
transaction, so a failure keeps the previous rows. Its state (`last_reindex_at`,
`last_error`, `pages`) is in `.ivar/spool/memory/_reindex.json`, beside `_sweep.json`
and `_consolidate.json`, which holds the session page consolidation's `last_run_at`,
`last_error`, `written_total` and one marker per conversation;
a pass that indexes and removes nothing does not rewrite it. The `ivar` that builds the
index owns it; `ivar doctor` reports a failed reindex, or a lock it could not take, as
`memory.index_failed`.

### Anchors and usage (schema 4)

Schema 4 adds the anchors of a page and a record of how `memory_query` is used. Anchors are
resolved against `graph.db` by the reindex, so they are a cache like the rest of the index.

| Table or column | Meaning |
| --- | --- |
| `page_anchors` | one row per anchor: `page_path`, `repo`, `path`, `symbol` (null for a file anchor). Text keys, never graph row ids. Rewritten when the page hash changes; deleted with the page. Indexes `page_anchors_page`, `page_anchors_target`, `page_anchors_symbol` |
| `pages.anchors_pending` | `1` when the page was indexed without a readable `graph.db`; the next reindex with a graph resolves it |
| `memory_usage` | one row per `memory_query`: `ts`, `source` (`cli`, `mcp`, `hook`), `session`, `query`, `filters`, `page_count`, `observation_count`, `duration_ms`, `error`. Kept 30 days |
| `memory_misses` | `kind` (`empty`, `followup`, `skipped`), `session`, `query`, `filters`, `pattern`, `usage_id`, `fallback`. Kept 30 days |

### Coordination (schema 5)

Schema 5 adds the handoffs one session leaves for the next and the messages sessions send
each other. `queue` is a feature name, or empty for the hall queue. `to_kind` and `to_value`
name the recipient, empty when the row is for anyone on the queue. List columns hold JSON
arrays of strings. Times are Unix seconds.

| Table | Meaning |
| --- | --- |
| `handoffs` | one row per handoff: `id`, `queue`, `to_kind`, `to_value`, `owner_key`, `owner_provider`, `summary`, `pending_tasks`, `open_decisions`, `modified_files`, `state`, `created_at`, `expires_at`, `accepted_by`, `accepted_at`, `closed_at`. `state` goes from `open` to `accepted`, `cancelled` or `expired`; `closed_at` records when it left `open` (`expires_at` for an expired row). A terminal row is deleted 30 days after `closed_at`. Indexes `handoffs_state_queue`, `handoffs_owner` |
| `messages` | one row per message: `id`, `queue`, `to_kind`, `to_value`, `sender_key`, `sender_provider`, `subject`, `body`, `state`, `created_at`, `expires_at`, `popped_by`, `popped_at`, `closed_at`. `state` goes from `pending` to `popped`, `cancelled` or `expired`; `closed_at` records when it left `pending` (`expires_at` for an expired row). A terminal row is deleted 30 days after `closed_at`. Indexes `messages_state_queue`, `messages_sender` |

These tables are primary data, not a cache: no reindex rebuilds them and `ivar graph clean`
never touches them. The memory sweep of the `ivar graph mcp` leader deletes terminal rows
after 30 days, and `ivar memory clean` deletes the whole database.

### Request fingerprints (schema 6)

Schema 6 adds one normalized fingerprint for every `session.prompted` observation whose
`origin` is `user`, so repetition stays visible after the 30-day observation retention. A
`harness` prompt never has one. `ivar automation scan` reads the table, read-only, and groups its
rows.

| Table or column | Meaning |
| --- | --- |
| `request_fingerprints` | `id`, `observation_id`, `session_id`, `feature`, `day`, `normalized`, `created_at`. Indexes `request_fingerprints_day`, `request_fingerprints_observation` |
| `observation_id` | the `observations.id` the fingerprint came from. Not a foreign key and not unique: the observation is deleted after 30 days and the fingerprint is not, and SQLite can reuse a freed id |
| `day` | the UTC date (`YYYY-MM-DD`) of the prompt |
| `normalized` | the sanitised prompt body lowercased and stripped of accents, with paths, ids, numbers and high-entropy tokens replaced by `<path>`, `<id>`, `<n>` and `<token>`, then Portuguese and English stopwords removed and whitespace collapsed |
| `request_fingerprints_fts` | full-text index over `normalized`, kept by two triggers |

The row is written in the transaction that stores the observation, so a replayed spool line
adds none. The migration that creates the table also adds one for every retained `user`
prompt already in `observations`. The memory sweep deletes a fingerprint whose `day` is more
than 90 days ago; observation retention does not change. `ivar memory clean` deletes the
whole database. A scheduled agent run cannot reach the capture spool, so its prompts never
become fingerprints.

### Automation decisions (schema 7)

Schema 7 adds what the human answered to a proposal to automate a recurring request (see
[Automation decision](../glossary.md#health-and-state)). It is personal data, not a cache:
no reindex rebuilds it and `ivar graph clean` never touches it.

| Table or column | Meaning |
| --- | --- |
| `automation_decisions` | `id`, `kind` (`accepted`, `declined` or `deferred`), `intent`, `form`, `artifact`, `until`, `created_at`, `updated_at` (RFC 3339 UTC). Checks keep each field to its kind |
| `form`, `artifact` | set only for `accepted`: `script`, `skill`, `agent` or `procedure`, and the automation's path relative to the hall |
| `until` | set only for `deferred`: the last day, `YYYY-MM-DD`, the deferral holds |
| `automation_decision_texts` | `decision_id` and `normalized`, one row per text the decision covers; primary key `(decision_id, normalized)`, index `automation_decision_texts_normalized`. Deleted with the decision |

A group matches a decision when **any** of its normalized texts is in the decision's set. Only
`ivar automation decide`, `renew` and `undo` write the tables; `ivar automation scan` reads
them and never writes. The memory sweep maintains them: it adds to each `declined` and
`deferred` decision the texts of the groups that currently match it, deletes a `declined`
decision that no fingerprint of the 90-day window matches any more, and deletes a `deferred`
decision the day after its `until`. An `accepted` decision never expires. One whose artifact no
longer exists is ignored by matching, so its group is a candidate again, and `ivar doctor`
reports it as `automation.artifact_missing`. `ivar memory clean` deletes the whole database.

### Request fingerprints and the provider session (schema 9)

Schema 9 adds `request_fingerprints.native_session_id`, the provider's own session id of the
prompt, copied from its observation. A prompt typed outside an `ivar` session has an empty
`session_id`, and the scan counts it as a session by this id instead. The migration fills the
column from each fingerprint's observation; a fingerprint whose observation the retention already
removed keeps it empty.

### Script approvals (schema 8)

Schema 8 adds `script_approvals`, the content hashes a human approved for scripts with
`ivar script approve`. It is personal data: `memory.db` is local to the machine, and only the
binary writes the table. It is not a cache, so no reindex, sweep or rebuild touches it.

| Table or column | Meaning |
| --- | --- |
| `script_approvals` | `path` (primary key), `sha256`, `approved_at` |
| `path` | the script's path relative to the hall root, `/`-separated, e.g. `.ivar/scripts/deploy.sh` |
| `sha256` | lowercase hex SHA-256 of the file's bytes when it was approved. The content is never stored |
| `approved_at` | RFC 3339 time of the approval |

Approving a path again replaces its row, so a path has at most one approval. A script is
**approved** while its current SHA-256 equals the row's and **unreviewed** otherwise. Reading
approvals (`ivar script check`, `ivar script list`, the session brief) never creates or
migrates the file: a missing or older `memory.db` means nothing is approved.
`ivar memory clean` deletes the whole database, approvals included, and every script is
unreviewed afterwards.

### Context snapshots (schema 10)

Schema 10 adds the inventories of [`ivar context`](../guides/context-inspect.md#snapshots)
([ADR 0014](../adr/0014-context-data-lives-in-memory-db.md)): ids, hashes, sizes and
counts, never content. A row with no `name` is a session's automatic snapshot and is
pruned after 30 days.

| Table | Columns |
| --- | --- |
| `context_snapshots` | `id`, `name` (unique), `session_id`, `created_at`, `model`, `profile_hash` |
| `context_snapshot_sources` | `snapshot_id` (deleted with its snapshot), `source_id`, `part`, `class`, `scope`, `hash`, `bytes`, `tokens_min`, `tokens_max`, `basis`, `counted` |

### Context telemetry (schema 11)

Schema 11 adds the usage [`ivar context report`](../guides/context-inspect.md#session-usage)
imports from harness logs: counts, ids and model names, never content. `NULL` means the
harness did not report it. Sessions are pruned 30 days after their last import.

| Table | One row per |
| --- | --- |
| `context_session_totals` | harness session: totals, cost and its source, unreadable lines, log size |
| `context_requests` | model request of that session, by agent and request id |
| `context_loads` | source the session's snapshot says it loaded |

The opt-in OmniRouter gateway uses the same tables with `harness = 'omnirouter'`: one
`context_session_totals` row per OmniRouter session id and one `context_requests` row per
provider and model of it (`request_id` is `provider/model`). Its `session_id` is always
empty and it has no `context_loads`.

### Findings history (schema 12)

Schema 12 adds what each [`ivar doctor`](../reference/doctor-findings.md#history-and---since) run
reported: codes, subjects, severities and a hash of the evidence, never content. Runs older than
90 days are deleted with their findings.

| Table | One row per |
| --- | --- |
| `findings_runs` | doctor run: `id`, `at`, `manifest_hash` (of `ivar.json`), `ivar_version` |
| `findings_history` | finding of a run: `run_id` (deleted with its run), `code`, `subject`, `evidence_hash`, `severity` |

### Moving a legacy graph

Before the split the graph lived at `.ivar/memory.db`. The first command that opens
the graph with a newer `ivar` finds a `memory.db` carrying the `files` and `symbols`
tables and no memory `application_id`, and moves it. `graph_misses` is not
required, because a graph last written by v0.10.0 does not have it:

1. it takes `.ivar/memory.lock`, then `.ivar/graph.lock`;
2. it folds the WAL into the file (`PRAGMA wal_checkpoint(TRUNCATE)`, then
   `PRAGMA journal_mode = DELETE`);
3. it renames `memory.db` to `graph.db` in one step;
4. it creates the new `memory.db`. A leftover `memory.db-shm` or `memory.db-journal`, or an empty
   `memory.db-wal`, is removed first; a `memory.db-wal` that still holds frames
   stops the move, because SQLite would replay it into the new file. The new
   file is built as `memory.db.new` and renamed into place once its schema is
   committed, its WAL folded in (`PRAGMA wal_checkpoint(TRUNCATE)`) and its
   connection closed, so a crash mid-creation leaves only `memory.db.new`, which
   the next open discards.

The move is a rename, not a copy, and an interrupted move finishes on the next open.
When another process still has the legacy file open (typically an MCP server of an
older `ivar`), the journal mode change is refused, nothing is moved, and the command
fails with `memory.split_busy`. A legacy file locked by another connection while
it is being recognised fails the same way. The probe only sees connections that have run a
statement; every `ivar` open path runs one right after opening, so an older `ivar`
is always seen. Opening a session finishes the move too, and turns a busy legacy
file into a warning. Best-effort hook writes never move it; they skip recording
until the move has happened.

### No downgrade

An older `ivar` that opens the new `memory.db` creates graph tables inside it. No data
is lost: `ivar doctor` reports `memory.db_polluted`. Stop the older `ivar`, then run
`ivar memory status`, which reopens the file for writing and drops those tables.
Going back to an older `ivar` for good means deleting the new `memory.db` with
`ivar memory clean` first.
