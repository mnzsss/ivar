# On-disk format: context data

The tables `ivar context` and `ivar doctor` add to the
[memory database](on-disk-format-databases.md#memory-database-ivarmemorydb).
They hold ids, hashes, sizes and counts, never content.

## Context snapshots (schema 10)

Schema 10 adds the inventories of [`ivar context`](../guides/context-inspect.md#snapshots)
([ADR 0014](../adr/0014-context-data-lives-in-memory-db.md)): ids, hashes, sizes and
counts, never content. A row with no `name` is a session's automatic snapshot and is
pruned after 30 days.

| Table | Columns |
| --- | --- |
| `context_snapshots` | `id`, `name` (unique), `session_id`, `created_at`, `model`, `profile_hash` |
| `context_sources` | `id`, `source_id`, `part`, `class`, `scope`, `hash`, `bytes`, `tokens_min`, `tokens_max`, `basis`, `counted` (schema 15) |
| `context_snapshot_links` | `snapshot_id` (deleted with its snapshot), `context_source_id` (schema 15) |

Since schema 15 each distinct source is stored once, in `context_sources`, and every
snapshot that holds it links to that row. Two sources are the same when all ten columns
other than `id` are equal. A snapshot holds one record per (`source_id`, `part`): the last
one given. Replacing, expiring or forgetting a snapshot deletes the sources no other
snapshot links to. The index `context_sources_hash (hash, basis)` makes the rows the token
cache.

The migration copies the rows of `context_snapshot_sources`, the table of schema 10, into
the two new tables and drops it, in the migration's transaction. An `ivar` that only knows
schema 14 refuses the migrated database as newer than it supports.

### Compaction

Deleting rows leaves free pages in `memory.db`. After its deletions, under `memory.lock`, the
hourly sweep runs `VACUUM` and `wal_checkpoint(TRUNCATE)` when the free pages are at least a
quarter of the file and at least 32 MiB. `graph.db` is not compacted.

`memory.lock` only keeps other sweeps out: `VACUUM` holds SQLite's write lock for its whole
run, so other writers wait for it or give up:

| Writer | Waits at most | When the compaction lasts longer |
| --- | --- | --- |
| a command or hook that opens `memory.db` to write, the session-start snapshot among them | 10 s | it fails; the snapshot is not saved |
| the hook that binds a subagent to its task | 250 ms | the task attempt is not recorded |
| the recording of memory queries and misses | 50 ms | the record is dropped, without a message |

`VACUUM` can need free disk space of up to twice the size of the file: it builds a temporary
copy, which may be in the temporary directory on another filesystem, and then writes it back
through the WAL next to `memory.db`. A compaction that fails, for a full disk or a busy
database, leaves the file as it was and is not reported; the next sweep tries again.

## Context telemetry (schema 11)

Schema 11 adds the usage [`ivar context report`](../guides/context-inspect.md#session-usage)
imports from harness logs: counts, ids and model names, never content. `NULL` means the
harness did not report it. Sessions are pruned 30 days after their last import.

| Table | One row per |
| --- | --- |
| `context_session_totals` | harness session: totals, cost and its source, unreadable lines, log fingerprint (each log file's path, size and modification time) |
| `context_requests` | model request of that session, by agent and request id |
| `context_loads` | source the session's snapshot says it loaded |

The opt-in OmniRouter gateway uses the same tables with `harness = 'omnirouter'`: one
`context_session_totals` row per OmniRouter session id and one `context_requests` row per
provider and model of it (`request_id` is `provider/model`). Its `session_id` is always
empty and it has no `context_loads`.

## Findings history (schema 12)

Schema 12 adds what each [`ivar doctor`](../reference/doctor-findings.md#history-and---since) run
reported: codes, subjects, severities and a hash of the evidence, never content. Runs older than
90 days are deleted with their findings.

| Table | One row per |
| --- | --- |
| `findings_runs` | doctor run: `id`, `at`, `manifest_hash` (of `ivar.json`), `ivar_version` |
| `findings_history` | finding of a run: `run_id` (deleted with its run), `code`, `subject`, `evidence_hash`, `severity` |

## Optimizer proposals

[`ivar context optimize`](../guides/context-optimize.md) keeps one JSON file per
proposal in `.ivar/context/proposals/<id>.json`, local to the hall and ignored
by git. Writing them is not a workspace, memory or config change.

| Field | Meaning |
| --- | --- |
| `schema_version` | `1` |
| `id` | first 12 hex characters of the sha256 of the canonical JSON of `origin`, `destination` and `edit` |
| `layer` | `deterministic` (the binary) or `semantic` (the `ivar-audit-context-rules` skill) |
| `origin`, `destination` | hall-relative `path` and the inventory `source` id when there is one; `destination` adds `kind` (`policy`, `instruction`, `skill`, `memory`, `automation`, `config` or `repo_file`) and `exists` |
| `reason` | text, ending in the usage that ranks it |
| `evidence` | finding codes and source ids, never content |
| `edit` | a unified diff against the hashed files; absent when `applicable` is false |
| `sources` | `[{path, sha256}]`: the full content hash of every file the edit reads or replaces |
| `applicable` | whether `edit` can be applied |
| `created_at` | RFC 3339 |

### Semantic cache

`ivar doctor --semantic` keeps `.ivar/context/semantic-cache.json`, local to the hall and ignored
by git. It holds no text: not evidence, not excerpts, not the agent's advice.

| Field | Meaning |
| --- | --- |
| `schema_version` | `2`; a cache with another one counts as empty |
| `key` | sha256 over the sorted ids of the hall's canonical sources with their full content hashes, the version of the `ivar-audit-context-rules` skill and `schema_version` |
| `findings` | `[{code, source_ids, severity, confidence, pieces}]`; severity is `warning`. `pieces` maps a source id to the byte where the piece the finding was raised on starts; absent means the start of the source |
| `covered` | source id to the hash of the text it had when it was last analysed |
| `partial` | source id to `{hash, offset}` for a source read in pieces that the next run does not start over: the hash of the text being read and the byte the next run reads from |
| `proposal_pieces` | proposal id to the `pieces` of a saved proposal raised on a later piece; absent when there is none |
| `turns` | `{last_sent, beside}`; absent counts as never sent. `last_sent` maps a candidate source id to the number of the run that last sent it, the order in which covered sources are sent again. `beside` maps a source id, then the byte its piece starts at, to the id of the last source that piece took in turn beside it |
| `skill_version` | version of the `ivar-audit-context-rules` skill that wrote the cache; with another one, or none, `covered`, `partial`, `findings`, `proposal_pieces` and `turns` are not used |

One run sends as many sources as one prompt holds, the ones `covered` does not hold at their current
hash first, then the others, least recently sent first. Beside a piece of a long source, the short
ones go in id order after the one `turns.beside` names. The cached findings are reused and marked `cached` in the output once nothing is left to
cover and `key` matches. A finding of an earlier run stays while its sources are unchanged and at
least one was not sent again. For a source read in pieces, that means the piece the finding was
raised on. A cache with another key, an unknown code or an id that is not a
source of the hall is not reused. A run whose proposals cannot be saved does not write the cache, so the next one asks
again.

`backup/<id>/<path>` holds the copy of each hall file an apply replaced.
`ivar context forget` with no flag deletes the whole directory.

## Task attempts (schema 13)

Schema 13 adds which harness subagents ran a task, so [`ivar context report`](../reference/commands/context.md#ivar-context-report)
can attribute usage per task. The memory capture hook writes the row itself when a subagent prompt opens with `agent:<feature>/<task>`; a manual bind of the same id keeps that attempt. [`ivar context bind`](../reference/commands/context.md#ivar-context-bind) appends one
row per dispatch: ids only, never content. They are kept until `ivar context forget`, like named snapshots.

| Table | One row per |
| --- | --- |
| `context_task_attempts` | dispatch of a task: `task` (`<feature>/<task>`, the key of its `agent:<feature>/<task>` snapshot), `attempt` (from 1: the first is the task's own agent, every later one a retry), `agent_id` (the id the harness gave the subagent), `bound_at` |

## Hall capture proxy

`ivar context capture on` writes `.ivar/context/capture-proxy.json` (0600) from the proxy
process itself: `proxy_id`, `pid`, `pid_start`, `port`, `base_url`, `started_at`. The
secret token is part of `base_url`. The same URL is the `env.ANTHROPIC_BASE_URL` of the
hall's `.claude/settings.local.json`, which ivar writes with the process umask (typically
0644), not 0600, so the token is readable there by anyone who can read the hall. `on`, `off`, `status`, the capture purge and
`ivar doctor` read it; `off` removes it. Captures of the proxy live in
`.ivar/context/captures/<proxy_id>/`, a new UUID on every `on`; the purge at
`ivar session start` skips the directory of a running proxy.

A capture's metadata carries an optional `response_request_id`: the `request-id` header of the
upstream response, present only when the upstream sent one. `schema_version` stays 1. It equals the
`requestId` of the Claude Code transcript, which is how a capture is matched to a session.

A session Claude Code or Codex starts without an ivar session gets a snapshot whose
`context_snapshots.session_id` is `native:<harness>:<native_session_id>` (`<harness>` as
`claude-code` or `codex`), which never collides with an ivar session UUID.
