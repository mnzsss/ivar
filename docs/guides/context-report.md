# Reading session token usage

Run `ivar context report <session>` with an ivar or harness session ID.
Omit the ID for the last imported session. The command imports new Claude
Code and Codex usage records, including Codex hosted by T3, before reporting.

Compare observed input, cached input, input attributed to the corresponding
inventory snapshot and the unattributed remainder. Costs come from the harness
where available or from ivar's price table for supported models. Missing
measurements appear as `unknown`.

## Every imported session

`ivar context report --list` prints one line per imported session (harness,
session ids, import time, requests, observed input, cached, output and cost)
and a total. A total is unknown when any session with requests is missing
that value. Missing values from sessions with zero requests count as zero.
Any cost reported by a zero-request session is included in the total.
`--list` takes no session id.

The attributed input is an estimate from the snapshot `ivar` took when the
session started (`attributed_basis: "start_snapshot"` in `--json`). A session
that did not start through `ivar` gets its snapshot when its first hook event
is captured: a detached `ivar context snapshot --native <harness>:<id>` records
it under the key `native:<harness>:<native_session_id>`, so the report attributes
its first request too. If that process fails, no snapshot exists and the
session is unattributed.

Request captures made by the hall proxy (`ivar context capture on`) belong to
no ivar session. The report matches each capture's `request-id` response header
with the `requestId` of the session's imported requests and lists only those.
A capture whose upstream sent no `request-id` matches no session, and its
profile comparison is unavailable.

## Consumption per agent

Each session also reports `consumption`, including the session total. For
Claude Code, the report includes one row per agent, retries and independent
tasks. `ivar-execute` ties each subagent to its task
with `ivar context bind <feature>/<task> <agent_id>`; a task's usage is the sum
over its bound agent ids, and the second and later agents of a task are its
retries, in their own column. An `agent_id` with no bound task stays
`unattributed` (`no agent_id at dispatch`). Claude Code requests are
deduplicated by `requestId`.

A Codex session's total includes usage from its subagents' rollouts at any
depth. ivar follows the parent thread ID in each subagent rollout's
`session_meta`. The report lists Codex usage under `unattributed` as `unknown`
(`codex: no agent_id in rollout`), with no per-agent rows and `unknown` for
task and retry usage. Request retries are `unknown` for both Codex and the
gateway.

## Is the task's context stale?

`ivar context check <feature>/<task>` hashes every source of the task's
`agent:<feature>/<task>` snapshot again. `ivar feature execute start` saves that
snapshot for every packet of the plan, with the packet's `include` ids, read
from the feature's worktrees wherever you run it. `--resume` and
`accept-revision` save it for packets that have none, and add a new `include`
to a saved snapshot while no agent is bound to the task. `check` prints
`context: fresh`, `stale` (a source changed or no longer resolves; a changed
policy names the action: re-dispatch the task) or `unknown` (an include the
snapshot never recorded). On a `memory.db` an older ivar wrote, `check` and
`diff` are blocked and name `ivar memory status`, which migrates it.

[Command reference](../reference/commands/context.md#ivar-context-report) ·
[Session usage and gateway coverage](context-inspect.md#session-usage)
