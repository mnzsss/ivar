<!-- Generated from clap by tests/static_checks/docs_reference.rs. Do not edit by hand: run
     `IVAR_UPDATE_DOCS=1 cargo test --test static_checks`. -->

# `ivar migrate`

Advance `ivar.json`'s schema version (interactive; shows the change, then asks). Only ever needed after upgrading `ivar` to a build whose format is newer than the one your hall was written with. Local state migrates itself; `ivar.json` is committed, so advancing it is a decision you make and then commit. `--rollback` undoes the last migration while nothing in the file needs it.

| flag | value | default | description |
| --- | --- | --- | --- |
| `--rollback` |  |  | Take `ivar.json` back one schema version instead of forward. Refused, naming them, while the file uses settings the older version lacks |

