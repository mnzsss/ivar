<!-- Generated from clap by tests/static_checks/docs_reference.rs. Do not edit by hand: run
     `IVAR_UPDATE_DOCS=1 cargo test --test static_checks`. -->

# `ivar workflow`

Show which model each stage runs on


## `ivar workflow resolve`

Show the model policy each stage runs on, and where it came from. Stages are `plan`, `implementation` and `code_review`. Each lists its candidates in order. A stage takes its whole list from the first layer that declares it: this run's `--override-json`, then the `workflow` in your `.ivar/local.json`, then the hall's `workflow` in `ivar.json`. A stage no layer declares is `inherit`: the skill keeps its current behavior. `fallback_cooldown_seconds` resolves the same way and is 300 when none sets it. Reading only; nothing is changed.

| flag | value | default | description |
| --- | --- | --- | --- |
| `--override-json` | `<JSON>` |  | A workflow policy for this run only, as JSON, shaped like `ivar.json`'s `workflow` |

