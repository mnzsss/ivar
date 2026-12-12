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
| `context_snapshot_sources` | `snapshot_id` (deleted with its snapshot), `source_id`, `part`, `class`, `scope`, `hash`, `bytes`, `tokens_min`, `tokens_max`, `basis`, `counted` |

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

## Task attempts (schema 13)

Schema 13 adds which harness subagents ran a task, so [`ivar context report`](../reference/commands/context.md#ivar-context-report)
can attribute usage per task. [`ivar context bind`](../reference/commands/context.md#ivar-context-bind) appends one
row per dispatch: ids only, never content. They are kept until `ivar context forget`, like named snapshots.

| Table | One row per |
| --- | --- |
| `context_task_attempts` | dispatch of a task: `task` (`<feature>/<task>`, the key of its `agent:<feature>/<task>` snapshot), `attempt` (from 1: the first is the task's own agent, every later one a retry), `agent_id` (the id the harness gave the subagent), `bound_at` |
