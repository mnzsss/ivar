<!-- Generated from clap by tests/static_checks/docs_reference.rs. Do not edit by hand: run
     `IVAR_UPDATE_DOCS=1 cargo test --test static_checks`. -->

# `ivar context`

Inspect the context agents receive: what it is and what it costs


## `ivar context inspect`

Show what context a session here will receive, what it costs and what ivar cannot see. Static by default. Only `--save` writes a snapshot. Tokens are always a range with the method that made them; bytes are exact. `--json` prints the `ivar.context.inspect/1` schema with every source.

| flag | value | default | description |
| --- | --- | --- | --- |
| `--detail` |  |  | List every source, not only the class totals |
| `--class` | `<class>` |  | Show one class and its sources: policy, instruction, skill, tool_schema, memory, injected or external |
| `--model` | `<model>` |  | Count tokens for this model (default: claude) |
| `--save` | `<name>` |  | Keep this inventory as a snapshot until you delete it |
| `--include` | `<id>` |  | With `--save agent:<feature>/<task>`, also record this task context id (`instruction:`, `memory:` or `graph:`). Repeat for each include |
| `--live-mcp` |  |  | Connect to each hall MCP server to measure its tool catalog. A server that needs a login is measured with the hall token `ivar mcp auth` stored; without one it stays unknown and is not contacted |
| `--full` |  |  | Add absolute paths and full hashes to the export. Check it before sharing |


## `ivar context suggest`

Suggest context sources for a feature task packet. A skill in the task's scope is `available`, costed by its catalog entry, until the packet's `**Context:** include` names it.

| argument | required | description |
| --- | --- | --- |
| `feature` | yes |  |
| `task` | yes |  |


## `ivar context skills`

Rank local skills for a query using catalog metadata and retained direct use. Searches the current Hall and repo inventory plus global user skills. Outside a Hall, searches global user skills. Categories and the optional phase affect ordering. The report keeps candidates with unknown exposure and shows unknown history when direct use could not be established. Returns up to eight suggestions and leaves native activation intact. `--json` prints the `ivar.context.skills/1` schema.

| flag | value | default | description |
| --- | --- | --- | --- |
| `--query` | `<QUERY>` |  | Search terms for ranking |
| `--repo` | `<REPO>` |  | Registered repo to use for ranking |
| `--phase` | `<PHASE>` |  | Explicit phase to align with skill metadata |
| `--compare-flat` |  |  | Compare ranked results with a metadata-only control on the same eligible pool |


## `ivar context profile`

Show the context profile a session here would use, and where each setting comes from. Layers apply hall, then `.ivar/local.json`; `--profile` chooses which profile resolves. Names the profile cites that the hall does not have are errors, as they are for `session start`.

| flag | value | default | description |
| --- | --- | --- | --- |
| `--profile` | `<name>` |  | Resolve this profile instead of the default |


## `ivar context diff`

Compare two context snapshots: sources added, removed and changed. Name a snapshot saved with `inspect --save`, or a session id for the snapshot taken when that session started. Bytes always compare; tokens counted with different methods or factors are `incomparable`.

| argument | required | description |
| --- | --- | --- |
| `before` | yes | The older snapshot |
| `after` | yes | The newer snapshot |


## `ivar context optimize`

Propose where context should live, show the exact edit, and apply only what you approve. Proposals come from findings, the inventory and usage, each with an origin, a destination and a reason. With no flag (or `--dry-run`) it shows the diffs and changes no hall file; it saves the proposals under `.ivar/context/proposals/`. `--apply` writes hall files only, after a backup; a repo file is never written, its proposal becomes a plan draft in `--feature`. A proposal whose sources changed is refused.

| flag | value | default | description |
| --- | --- | --- | --- |
| `--dry-run` |  |  | Show the proposals and their diffs and change nothing (the default) |
| `--apply` | `<id>` |  | Apply these proposals, by id |
| `--yes` |  |  | Apply without asking. Required when no terminal can be asked |
| `--feature` | `<name>` |  | The existing feature a repo-file proposal becomes a plan draft in |


## `ivar context forget`

Delete what the context module stores. With no flag, delete all of it

| flag | value | default | description |
| --- | --- | --- | --- |
| `--snapshot` | `<name>` |  | Delete this snapshot |
| `--telemetry` |  |  | Delete imported telemetry |
| `--captures` |  |  | Delete all request captures |


## `ivar context bind`

Tie a harness subagent to the task it was dispatched for. Appends an attempt to `<feature>/<task>`: the first is the task's own agent, every later one a retry. `ivar context report` then sums usage per task by these ids. You rarely call it: when a subagent prompt starts with `agent:<feature>/<task>`, the capture hook binds the `agentId` of the tool result by itself, once per id. Call it as the fallback, with the id the harness gave the subagent; when it gave none, do not call it.

| argument | required | description |
| --- | --- | --- |
| `task` | yes | The task, as `<feature>/<task>` |
| `agent_id` | yes | The id the harness gave the subagent |


## `ivar context usage`

Show which skills, tools and MCP servers recorded sessions used. Reads the tool calls `memory.db` already holds, kept 30 days: per skill the invocations, sessions, last use, bytes loaded at start and their ratio (a skill never used sorts first); per tool and MCP server the calls, sessions and failures. Names and counts only, never a call's input. `--json` prints the `ivar.context.usage/1` schema.

| flag | value | default | description |
| --- | --- | --- | --- |
| `--since` | `<Nd>` |  | Only calls from the last N days, as `7d` (limited to the 30-day retention) |
| `--detail` |  |  | Include a conservative summary of historical skill-selection evidence |


## `ivar context check`

Say whether the context a task's agent received is still current. Hashes every source of the `agent:<feature>/<task>` snapshot again. `context: stale` names the sources that changed or vanished and the action to take; `unknown` means a source was never recorded.

| argument | required | description |
| --- | --- | --- |
| `task` | yes | The task, as `<feature>/<task>` |


## `ivar context report`

Report the tokens a session's requests used, as its harness logged them. Imports what is new in the Claude Code and Codex logs, then shows what was observed, cached, attributed to the inventory and what it cost. Prompts and outputs are never stored. When the session has request captures, a captured section compares the input tokens the provider reported with ivar's approximate estimate for the same request body, lists captured tools the session's profile denies, and says whether tool schemas were deferred. Each session also carries `outcomes` (`delivery.*`, `guard.denied` and prompt counts) and, when a capture or the transcript measured it, `first_request` (the first request by class). `--list` sums the cost of the sessions that have one and reports `cost_unpriced_sessions`.

| argument | required | description |
| --- | --- | --- |
| `session` | no | An ivar or harness session id (default: the last one imported) |

| flag | value | default | description |
| --- | --- | --- | --- |
| `--list` |  |  | List every imported session on one line each, with a total |
| `--feature` | `<feature>` |  | Report the tokens and cost of every session a feature used |


## `ivar context calibrate`

Turn request captures into samples for the token calibration guide. Prints, per model family, the sample count, the 5th and 95th percentile of `reported_tokens / o200k_tokens` and the share of samples inside the current and the candidate range. Numbers only; it writes nothing and never edits the factor table.

| flag | value | default | description |
| --- | --- | --- | --- |
| `--captures` |  |  | Use the request captures of every retained session as the samples |


## `ivar context capture`

Capture the model requests of every Claude Code session in the hall. `on` starts a detached loopback proxy and points the hall's `.claude/settings.local.json` `env.ANTHROPIC_BASE_URL` at it. It needs `{"context":{"capture":{"enabled":true}}}` in `.ivar/local.json`. `off` stops it and removes only the value ivar wrote. While the proxy is down every Claude Code request in the hall fails: run `off`.


### `ivar context capture on`

Start the hall capture proxy and point the hall's Claude Code at it


### `ivar context capture off`

Stop the proxy and remove the base URL ivar wrote


### `ivar context capture status`

Say whether the proxy is `running`, `down` or `off`

