# On-disk format: the `workflow` setting

Part of the [on-disk format](on-disk-format.md) contract. `workflow` arrived with `ivar.json` v8
([versions](on-disk-format-versions.md)) and says which provider and model each stage of a feature
runs on. A user's `.ivar/local.json` takes the same object, and a run can pass one for itself.

```json
{
  "version": 8,
  "workflow": {
    "fallback_cooldown_seconds": 300,
    "models": {
      "plan": [{ "provider": "claude-code", "model": "opus" }],
      "implementation": [
        { "provider": "claude-code", "model": "sonnet" },
        { "provider": "codex", "model": "sol", "reasoning_effort": "xhigh" }
      ],
      "code_review": [
        { "provider": "codex", "model": "sol" },
        { "provider": "codex", "model": "sol", "runner": "codex-cli" }
      ]
    }
  }
}
```

## Shape

- The stages are `plan`, `implementation` and `code_review`. Any other key under `models` is an
  error, and so is an unknown key anywhere else in the object.
- A stage lists its candidates in the order they are tried. A stage that declares a list needs at
  least one entry; leave the stage out to inherit.
- An entry names a `provider` registered in `providers.available` and a `model`, kept as the
  provider writes it. `reasoning_effort` is optional. `runner` is `harness` when absent;
  `codex-cli` is valid only for `codex` in `code_review`.
- No list repeats a provider, model and runner. The same model under another runner is a different
  candidate.
- `fallback_cooldown_seconds` is a positive number of seconds, 300 when no layer sets it.

## Precedence

A stage takes its whole list from the first layer that declares it: the run's `--override-json`,
then `.ivar/local.json`, then `ivar.json`. A stage no layer declares is `inherit`, and the skill
keeps its current behavior. `fallback_cooldown_seconds` resolves the same way on its own.
`ivar workflow resolve` reports each stage's list and the layer it came from, and the layer the
cooldown came from (`fallback_cooldown_source`: `override`, `local`, `hall` or `default`).

`.ivar/local.json` is not migrated with `ivar.json`: it holds one person's choices, and its
`version` (1) is only there to refuse a file a newer build wrote. Its `workflow` key is optional,
the other keys of the file are unchanged, and an invalid `workflow` there blocks reading the file,
as any other invalid key does.

## Rollback

`ivar migrate --rollback` from v8 writes v7 back, byte for byte, while the file has no `workflow`.
With `workflow` present it refuses and changes nothing, because dropping it would change which
models a feature runs on.

## Cooldown state

Fallback keeps one local file, `.ivar/workflow/state.json`, guarded by
`.ivar/workflow/state.lock`, in the hall's own `.ivar/`. It holds the open attempts, the writer
reservations and the cooldowns that `ivar workflow select` and `ivar workflow record` share
between every run in this hall on this machine; another hall on the same machine keeps its own. A
cooldown covers one provider instance, or one model on it, never the whole provider. The file is
not part of `ivar.json`, never enters a feature snapshot and is not committed.

Deleting it forgets the cooldowns, **and also the open attempts and the writer reservations**: a
packet whose writer child is still running could then be reserved a second time. Before deleting
it, confirm that no writer child is live. To release one stuck reservation instead, `select`
answers `writer_busy` with `holder_attempt_token` and `holder_run_id`. The coordinator on the
Run Receipt reconciles it on resume, finding the child by its recorded thread id or by the
`attempt:<token>` marker on the first line of the dispatch. It releases the reservation only with
evidence: a terminal child is recorded with `ivar workflow record <token> --terminal-json '<json>'`
from its activity, and `--outcome cancelled` is for a cancelled child, or for no child once the human
confirms. That keeps the rest of the state.
