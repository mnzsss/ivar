# Reading session token usage

Run `ivar context report <session>` with an ivar or harness session ID.
Omit the ID for the last imported session. The command imports new Claude
Code and Codex usage records, including Codex hosted by T3, before reporting.

Compare observed input, cached input, input attributed to the corresponding
inventory snapshot and the unattributed remainder. Costs come from the harness
where available or from ivar's price table for supported models. Missing
measurements appear as `unknown`.

[Command reference](../reference/commands/context.md#ivar-context-report) ·
[Session usage and gateway coverage](context-inspect.md#session-usage)
