<!-- Generated from clap by tests/static_checks/docs_reference.rs. Do not edit by hand: run
     `IVAR_UPDATE_DOCS=1 cargo test --test static_checks`. -->

# `ivar profile`

Manage the portable personal harness profile


## `ivar profile import`

Preview selected local assets and confirm their export to the linked Git clone

| flag | value | default | description |
| --- | --- | --- | --- |
| `--include` | `<kind>` |  | Asset category to export. Repeat to include more than one |
| `--session-start-script` | `<provider=path>` |  | Explicit local SessionStart script for claude-code or codex |
| `--expect` | `<fingerprint>` |  | Confirm the same selection and fingerprint shown in a preview |


## `ivar profile recover`

Recover an interrupted profile operation


## `ivar profile preview`

Show what restoring a pinned revision would change, without changing it

| argument | required | description |
| --- | --- | --- |
| `revision` | yes | Local commit, branch or fetched ref of the linked global repository |


## `ivar profile apply`

Restore the profile shown in a preview

| argument | required | description |
| --- | --- | --- |
| `fingerprint` | yes | Fingerprint shown by profile preview |


## `ivar profile rollback`

Preview or confirm reversal of the last activation

| argument | required | description |
| --- | --- | --- |
| `fingerprint` | no | Fingerprint shown by profile rollback |

