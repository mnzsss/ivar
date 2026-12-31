<!-- Generated from clap by tests/static_checks/docs_reference.rs. Do not edit by hand: run
     `IVAR_UPDATE_DOCS=1 cargo test --test static_checks`. -->

# `ivar sync`

Bring the local hall in line with `ivar.json`: clone missing repos, remove safe undeclared clones, materialise harness config, run setup scripts. Sync checks each undeclared clone against its origin and keeps it when local work is at risk or the origin cannot confirm it is safe to remove.

| flag | value | default | description |
| --- | --- | --- | --- |
| `--force-setup` |  |  | Run every repo's setup script even if it has already run for this version of the script. For when a script's effect was undone outside `ivar` — a deleted `node_modules`, a dropped database |

