# Deleting context records

Use `ivar context forget --snapshot <name>` to delete one saved inventory.
Use `ivar context forget --telemetry` to delete imported usage records.
With no flags, the command deletes both snapshots and imported telemetry
from the hall's local memory database, and the optimizer's proposals under
`.ivar/context/proposals/`. Those include the backups
[`ivar context optimize`](context-optimize.md#recovery) apply made, so restore
a file first if you still need its backup. It also deletes the cache of
[`ivar doctor --semantic`](../reference/doctor-findings.md#semantic-findings---semantic)
(`.ivar/context/semantic-cache.json`); the next `--semantic` run asks your agent again.

The harness logs stay on disk. Usage can be imported again from those logs.
Set `"context": {"telemetry": false}` in `ivar.json` to stop importing usage.

[Command reference](../reference/commands/context.md#ivar-context-forget)
