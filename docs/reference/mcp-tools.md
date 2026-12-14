# MCP tools

Part of the [command reference](commands.md). `ivar graph mcp` serves one MCP server
for the hall. It carries the code graph, hall memory and context inventory tools.
The memory tools, their lint codes and usage counts are in
[MCP memory tools](mcp-tools-memory.md).

## Server name

The server is `ivar`, so a provider sees it as `<hall>-ivar`. The command is still
`ivar graph mcp`. `serverInfo.name` is `ivar`.

The default surface lists 22 tools, including `graph_explore`, `graph_feedback`,
`context_inspect`, `context_suggest` and the eighteen `memory_*` tools.
`ivar graph mcp --tools all` lists 32 tools.
`graph_explore` and `memory_query` carry `anthropic/alwaysLoad`.
Every answer is bounded and paginated, and tools are enabled by group: see
[MCP output contract and tool groups](mcp-output-contract.md).

## Migration from `<hall>-graph`

Earlier versions registered the server as `graph`.

- `ivar sync` renames an unedited `graph` entry in `ivar.json` to `ivar`, then rewrites
  the provider config files. `<hall>-graph` disappears from them. A second `ivar sync`
  writes nothing.
- An edited `graph` entry, or an unrelated server already named `ivar`, stays as it is
  and `ivar sync` reports `graph.mcp_name_clash`. Rename the entry by hand and sync again.
- `ivar doctor` reports `mcp.legacy_name` (the manifest still has `graph`) and
  `mcp.provider_config_stale` (a provider file still has `<hall>-graph`). Both are fixed
  by `ivar sync`.
- A session opened before the sync keeps the old name until it restarts.
- `ivar` does not edit your own configuration. A rule such as `mcp__<hall>-graph__*` in a
  personal `settings.json` points at a server that no longer exists. Change it to
  `mcp__<hall>-ivar__*`.

## Approval

`ivar` approves the server, not single tools. On Claude Code the entry is
`<hall>-ivar` in `enabledMcpjsonServers`, so one approval covers all tools on the server,
including `memory_write_page`, `memory_patch_page` and `memory_delete_page`. Each
provider's permission mode decides whether it asks before a call.

## Context inventory

Call the read-only `context_inspect` tool to list source stubs (ID and class).
A page has 20: `limit` takes 1 to 50; pass `next_cursor` as `cursor` while
`truncated`. `class` keeps one class; `sort: "bytes"` lists the largest first.
Pass an ID as `source_id` for its evidence. `fields` selects `origin` and
`scope`, plus `cost` and `evidence` when opening (all four by default). The
inventory is static: MCP catalog costs are unknown.

A source the user deferred on demand (see
[Deferring an instruction on demand](../guides/context-inspect.md#deferring-an-instruction-on-demand))
is listed with `deferred: true` and its `reason`. Opening it also returns its
`content`, marked `trust: data`, in pages of up to 16,000 bytes; pass
`next_cursor` as `cursor` with the same `source_id` to continue. No other
source returns content, and the call takes no path, so it never widens what the
agent may read or do.

## Session guard and the tool names

The guard recognises `graph_explore` calls by name suffix. Claude Code and T3 use
`__graph_explore`, and so does Codex, whose MCP tools are `mcp__<server>__<tool>`. The
Codex name shape comes from Codex's tool naming and is pinned by a unit test, not measured
in a live guard payload. OpenCode and OMP use `-ivar_graph_explore` and `_ivar_graph_explore`.
Memory tool calls are not written to `usage`.

Capture classifies `memory_query`, `memory_read_page`, `memory_lint`, `memory_status`,
`memory_recent`, `memory_read_session_observations`, `memory_handoff_list` and
`memory_message_list` as reads. The other tools are writes.

## Task context suggestions

Call `context_suggest` with `feature` and `task` to get the same explained
candidates as `ivar context suggest <feature> <task>`. The task can be its
packet filename or stem. Qualify packet paths as `repo:path` when several
checkouts could own them. Each candidate records its source, scope, status,
required flag, byte size and estimated token range. Advisory budget excess and
unavailable sources appear in the report. The planner chooses which entries
to write into the packet.
