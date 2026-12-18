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
and a total. The request, input, cached and output totals are unknown when any
session with requests is missing that value. The cost total is the exception:
`cost_usd` sums the sessions that have a cost, and `cost_unpriced_sessions`
counts the sessions with requests that have none (a model outside the price
table, such as Codex `gpt-*` models). The total is partial whenever that count
is above zero, and the human output says so. Missing values from sessions with
zero requests count as zero. `--list` takes no session id. `--list --json` is the `list` member of the report and shares its `ivar.context.report/2` schema: `cost_usd` there is always a number, so read `cost_unpriced_sessions` to know whether it is partial.

A session's outcome counts cover the observations of its ivar session id and of its native session id, each row once. An ivar session that ran several harness sessions therefore reports the signals of all of them.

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

## Outcomes next to the context

Each session reports `outcomes`: counts, read from the events ivar already
recorded for that session, of every `delivery.*` event by name (`refused`,
`landed`, `merged`...), `guard.denied` and `session.prompted` (`prompts`). Every
prompt counts: ivar does not tell a correction from any other prompt.
`--feature` reports the same counts under the feature. Observations carry no
agent id, so outcomes are per session and per feature, not per attempt; retries
per task are in `consumption`. Only event names are counted, never their content.

## The first request by class

The start snapshot explains only what ivar loaded. When a request capture or the
transcript measures more, `first_request` splits the main agent's first request:
`native_tool_schema` and `mcp_tool_schema` (from a capture whose reported input
equals the first request's), and `hook_output` (from the capture, else from the
`hook_*` attachments the Claude Code transcript shows before the first request).
Each is an estimated range with its `source`. `harness_system` is the remainder:
the harness's system prompt and anything the other classes do not measure. The
section is absent when nothing measured a class. The captured requests carry the
same split, plus `system`, in `classes`. This split is independent of
`attributed`, which still comes from the start snapshot, so the two can overlap
on tool schemas. Latency is not measured: `latency` stays `deferred`.

## Consumption per agent

Each session also reports `consumption`, including the session total. For
Claude Code, the report includes one row per agent, retries and independent
tasks. `ivar-execute-approved-plan` ties each subagent to its task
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
