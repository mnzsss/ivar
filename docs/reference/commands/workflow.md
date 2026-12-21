<!-- Generated from clap by tests/static_checks/docs_reference.rs. Do not edit by hand: run
     `IVAR_UPDATE_DOCS=1 cargo test --test static_checks`. -->

# `ivar workflow`

Show which model each stage runs on


## `ivar workflow resolve`

Show the model policy each stage runs on, and where it came from. Stages are `plan`, `implementation` and `code_review`. Each lists its candidates in order. A stage takes its whole list from the first layer that declares it: this run's `--override-json`, then the `workflow` in your `.ivar/local.json`, then the hall's `workflow` in `ivar.json`. A stage no layer declares is `inherit`: the skill keeps its current behavior. `fallback_cooldown_seconds` resolves the same way and is 300 when none sets it; `fallback_cooldown_source` says which layer did. With `--feature`, an `--override-json` is also kept with that feature's active run, next to its Run Receipt, so a coordinator that resumes the run resolves again with the same `--feature` and gets the override back (`source: "override"`, plus `override_run_id`). A new run does not inherit it. Without `--feature`, or with no active run, the override applies to this call only. Reading only, except for that kept override.

| flag | value | default | description |
| --- | --- | --- | --- |
| `--override-json` | `<JSON>` |  | A workflow policy for this run only, as JSON, shaped like `ivar.json`'s `workflow` |
| `--feature` | `<FEATURE>` |  | The feature whose run the override belongs to. The override is kept with that run, and later calls with the same `--feature` apply it again until the run ends or another run starts |


## `ivar workflow select`

Pick the first candidate of a stage that is not cooling down. Takes one resolved stage, the candidates the harness can run and the indices already tried. A candidate whose instance, or whose model on that instance, failed recently is skipped; the first try after a cooldown ends is reserved for one caller. Answers `selected` with an `attempt_token` to report with `ivar workflow record`, `inherit`, `unavailable`, `cooling_down` with the earliest `retry_at`, or `writer_busy` when the same feature and task already has a writer, naming it as `holder_attempt_token` and `holder_run_id`. An index in `attempted` is never selected again, but its cooldown still counts: when nothing else can be chosen the answer is `cooling_down`, not `unavailable`. With a `writer`, a candidate on `opencode` is never selected: its T3 children run without the hall's guard, so it is listed under `excluded` as `writer_unguarded`. A `writer` is taken only from the feature's active run, under the `plan_fingerprint` its packet was prepared under, and not while a rename of the feature is unfinished. Never waits; the cooldown covers one provider instance or one model on it and lives in this hall's `.ivar/workflow/`.

| argument | required | description |
| --- | --- | --- |
| `stage` | yes | The stage to pick for |

| flag | value | default | description |
| --- | --- | --- | --- |
| `--request-json` | `<JSON>` |  | The request as JSON: `policy` (a resolved stage), `candidates` (`{index, provider_instance_id}`), `attempted` (indices) and, for a writer, `writer` (`{feature, task, run_id, plan_fingerprint}`) |


## `ivar workflow record`

Report how a selected attempt ended, and start the cooldown it earned. Pass `--outcome` (`succeeded`, `instance_rate_limited`, `instance_unavailable`, `model_unavailable`, `task_failed` or `cancelled`), or `--terminal-json` with the terminal evidence of the run to classify: a T3 `{status, run_id, error_items}` or a `codex-cli` `{source, run_id, exit_code, stderr_errors}`, which must match the runner the attempt was selected for. Evidence that is not terminal, or from the other runner, is refused and the attempt stays open. Reporting twice is safe.

| argument | required | description |
| --- | --- | --- |
| `attempt_token` | yes | The `attempt_token` that `ivar workflow select` returned |

| flag | value | default | description |
| --- | --- | --- | --- |
| `--outcome` | `<OUTCOME>` |  | How the attempt ended |
| `--terminal-json` | `<JSON>` |  | The terminal evidence of the run, as JSON, to classify |
| `--retry-at` | `<UNIX_SECONDS>` |  | A reliable time the provider can be tried again, in Unix seconds |


## `ivar workflow writers`

List the writer reservations a feature still holds. Each row is a task packet whose writer was selected and never reported: its `task`, the `run_id` of the ivar run that reserved it, the `attempt_token` that `ivar workflow record` takes, and the provider, model, instance and runner it was selected for. A coordinator that resumes a run lists these first and reconciles each one before it dispatches anything, whatever policy now resolves. Reading only; nothing is changed.

| argument | required | description |
| --- | --- | --- |
| `feature` | yes | The feature whose open writer reservations to list |

