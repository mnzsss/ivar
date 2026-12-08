# Comparing context snapshots

Use `ivar context diff <a> <b>` to compare what changed between two saved
inventories. Pass names from [`inspect --save`](context-inspect.md#snapshots)
or ivar session IDs. The first argument is the older inventory.

```sh
ivar context inspect --save before
# Make the hall configuration change.
ivar context inspect --save after
ivar context diff before after
```

The result lists added, removed and changed sources. Byte counts compare
directly. Token ranges require the same measurement method and factors version
or a stored count on the newer basis. Otherwise the result says
`incomparable`. Use `--json` for structured output.

[Command reference](../reference/commands/context.md#ivar-context-diff)
