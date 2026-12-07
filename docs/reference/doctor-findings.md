# `ivar doctor`: findings, severities and exit codes

`ivar doctor` reports every problem as one `Finding`. `ivar skill doctor`, `ivar memory lint`
and `ivar plan lint` use the same type. It needs no network unless you pass `--github`.

## Exit codes

| situation | exit code |
| --- | --- |
| no findings, or only `warning` and `info` findings | 0 |
| any `error` finding | 1 |
| any `warning` finding, with `--strict` | 1 |

`info` never changes the exit code. The JSON keeps every finding whatever the exit code; only the
exit code depends on severity. A hall that cannot be found at all exits 2, as for any command.

## Severities

* `error`: something is broken. Every code not listed below is an `error`, and so is every code
  added later until it is given another severity.
* `warning`: advisory; nothing is broken yet.
  * Legacy layouts and names: `hall.working_docs_legacy_location`, `memory.legacy_docs`,
    `memory.legacy_hall_index`, `mcp.legacy_name`, `provider.legacy_command_modified`.
  * Stale state that a sync or a later run fixes: `provider.skill_stale`, `provider.command_stale`,
    `mcp.provider_config_stale`, `instructions.managed_block_stale`, `integrate.staging_stale`,
    `graph.repo_stale`, `graph.watch_catchup_pending`.
  * User edits ivar will not overwrite: `provider.skill_modified`, `provider.command_modified`.
  * Pending work: `hall.sync_unpushed`, `hall.sync_in_progress`, `memory.page_uncommitted`,
    `memory.retention_overdue`.
  * `codex.trust_unverified`: ivar could not read the Codex configuration to check trust.
* `info`: `memory.db_not_checked`.

`ivar skill doctor` problems and `ivar plan lint` findings are `error`. `ivar memory lint` issues
keep the severity they had: `error` for page rules, `warning` for a broken anchor or a failed
reindex.

## Human output

Each finding starts with its severity, then the code and the text, then the fix:

```text
Problems in /home/me/hall:
  - [error] repo.bare_missing — `api` has not been cloned
    fix: Run `ivar sync` to clone it.
```

## `--json`

```json
{
  "ok": true,
  "schema": "ivar.doctor/1",
  "root": "/home/me/hall",
  "findings": [
    {
      "code": "repo.bare_missing",
      "severity": "error",
      "subject": "api",
      "message": "`api` has not been cloned",
      "evidence": null,
      "fix": { "action": "Run `ivar sync` to clone it." },
      "suppressible": false
    }
  ],
  "summary": { "error": 1, "warning": 0, "info": 0 }
}
```

`graph_watch_leader` and `removed` stay next to `findings` when they apply.

| field | meaning |
| --- | --- |
| `code` | a stable code, e.g. `repo.bare_missing` |
| `severity` | `error`, `warning` or `info` |
| `subject` | what it is about: a source id, a path or a name |
| `message` | the human text. Existing findings keep their text as it was |
| `evidence` | numbers and ids only, never file content; `null` when the check has none |
| `evidence.method` | `exact` (counted), `estimate` (derived) or `unknown` (not measurable) |
| `fix` | the fix; left out when a finding has no action, as in `memory lint` and `plan lint` |
| `fix.action` | the action to take |
| `fix.command` | the command that carries it out or verifies it, when there is one |
| `suppressible` | whether the finding can be silenced |

A consumer tells an error from a warning by `severity`, and an exact number from an estimate or an
unknown by `evidence.method`.
