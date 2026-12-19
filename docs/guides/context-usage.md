# Which skills and tools sessions use

`ivar context usage` shows what recorded sessions did with the context the hall
loads. It reads the tool calls `memory.db` already holds and changes nothing.

```sh
ivar context usage            # the whole retained window
ivar context usage --since 7d # only the last 7 days
ivar context usage --detail   # include skill-selection evidence
ivar --json context usage     # the `ivar.context.usage/1` schema
```

- **Skills** lists each skill in the inventory with its invocations (any recorded call that loads or touches the skill, not only
  `Skill` tool calls), distinct
  sessions, last use, the bytes it loads before the first prompt and the ratio
  of those bytes to invocations. A skill never used shows the ratio `never`
  (`never_used: true` and a `null` ratio in JSON) and sorts first.
- `--detail` adds a conservative summary of historical skill-selection
  evidence for each skill. JSON output includes the same evidence alongside
  the skill rows.
- **MCP servers** and **Tools** list calls, distinct sessions and failures. A
  call counts as failed when its observation carries the failure importance.

## The 30-day limit

ivar keeps tool calls for 30 days, and deletes a session whole once its newest
call is older. The output states the window it read (oldest call, sessions).
`--since` above 30d is limited to 30d, with a warning. A quiet skill may only
be quiet because few sessions were recorded; read the session count first.

Only names, counts and dates are shown, never a call's input. With no
`memory.db` the command succeeds and says so. Token cost stays with
`ivar context report`; removals stay with `ivar context optimize`.
