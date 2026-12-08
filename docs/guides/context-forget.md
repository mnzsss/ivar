# Deleting context records

Use `ivar context forget --snapshot <name>` to delete one saved inventory.
Use `ivar context forget --telemetry` to delete imported usage records.
With no flags, the command deletes both snapshots and imported telemetry
from the hall's local memory database.

The harness logs stay on disk. Usage can be imported again from those logs.
Set `"context": {"telemetry": false}` in `ivar.json` to stop importing usage.

[Command reference](../reference/commands/context.md#ivar-context-forget)
