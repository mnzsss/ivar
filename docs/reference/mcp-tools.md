# MCP tools

Part of the [command reference](commands.md). `ivar graph mcp` serves one MCP server
for the hall. It carries the code graph, hall memory and context inventory tools.

## Server name

The server is `ivar`, so a provider sees it as `<hall>-ivar`. The command is still
`ivar graph mcp`. `serverInfo.name` is `ivar`.

The default surface lists 22 tools, including `graph_explore`, `graph_feedback`,
`context_inspect`, `context_suggest` and the eighteen `memory_*` tools below.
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

Call the read-only `context_inspect` tool to list source stubs with their IDs
and classes. The default page has 20 stubs. Set `limit` from 1 to 50 and pass
`next_cursor` as `cursor` when `truncated` is true. Pass a stub's ID as
`source_id` to open its measurement evidence. `fields` selects `origin` and
`scope` on either call, plus `cost` and `evidence` when opening a stub. Opening
a stub defaults to all four fields. This tool uses the static inventory, where
MCP catalog costs are unknown.

A source the user deferred on demand (see
[Deferring an instruction on demand](../guides/context-inspect.md#deferring-an-instruction-on-demand))
is listed with `deferred: true` and its `reason`. Opening it also returns its
`content`, marked `trust: data`, in pages of up to 16,000 bytes; pass
`next_cursor` as `cursor` with the same `source_id` to continue. No other
source returns content, and the call takes no path, so it never widens what the
agent may read or do.

## Memory tools

None of the schemas takes `workspace`, `project`, `cwd`, `scopes` or `global`. The hall
is the scope. The read tools carry `readOnlyHint`. `memory_delete_page` carries
`destructiveHint`. A failure comes back as an MCP result with `isError`.

| Tool | Arguments | Result |
| --- | --- | --- |
| `memory_query` | `query` (required), `kind[]`, `tier`, `tag`, `limit` (default 10, maximum 20), `include_expired`, `feature` | Pages with title, kind, tier, path, excerpt and `pinned`. Each page lists up to 10 `anchors` `{repo, path, symbol?, broken}`, broken first. Observations appear only as a fallback, in a separate section. |
| `memory_read_page` | `path` | Frontmatter fields and body. Also reads `.ivar/memory/` pages. Refuses a file that is not a regular file or is larger than 256 KiB. |
| `memory_write_page` | `kind` and `title` (required), `body`, `slug`, `tags`, `pinned`, `relations[{type,target}]`, `expires_at`, `replace`, `feature` | `path`, `hash`, `indexed`, `similar`. |
| `memory_patch_page` | `path` (required), `old`, `new`, `tags`, `pinned`, `relations`, `expires_at`, `feature`; only `pinned` and `expires_at` on a `session` page | `path`, `hash`, `indexed`. |
| `memory_delete_page` | `path`, `feature` | `path`, `indexed`. |
| `memory_lint` | none | `issues`: a list of findings (`{subject, code, severity, message, evidence, fix, suppressible}`); `subject` is the page path. |
| `memory_review` | `feature`, `confirm`, `stale[{path, verdict: updated \| still_valid}]`, `not_required` | `feature`, `written`, `gaps`, `stale`, `preexisting_broken`, `warnings` and `last`. Without `confirm` it only reads. With `confirm: true` it records `memory.reviewed`, and refuses while a stale page has no verdict, or when `not_required` is given and the feature wrote a page. Outside a feature session it needs `feature`. |
| `memory_status` | none | The same block as `ivar memory status`, plus `anchors_pending` and 30-day `usage`: `queries_cli`, `queries_mcp`, `empty`, `followup`, `skipped` and `miss_rate_cli` / `miss_rate_mcp` (empty queries over queries, per source). |
| `memory_recent` | `limit` (default 20, maximum 100), `source_event` (prefix), `feature` | Observations, newest first, each with a one-line summary, and `drain_error` when the spool drain failed. |
| `memory_read_session_observations` | `session` (required), `limit` (default 50, maximum 100), `cursor` | Observations of one session, oldest first, `next_cursor` while more remain, and `drain_error` when the spool drain failed. |
| `memory_handoff_begin` | `summary` (required), `pending_tasks[]`, `open_decisions[]`, `modified_files[]`, `feature` or `hall`, `to.provider` or `to.session` | `handoff_id`, `expires_at`. |
| `memory_handoff_list` | `feature` or `hall`, `limit` (default 20, maximum 100) | Open handoffs the caller sees, newest first, and `notice`. |
| `memory_handoff_accept` | `handoff_id` | `status`: `claimed` with the `handoff` and `notice`, `already_claimed` or `none_pending`. Without `handoff_id` it claims the newest visible one. |
| `memory_handoff_cancel` | `handoff_id` (required) | `cancelled`. Only the owner can cancel, and only an open handoff. |
| `memory_message_send` | `body` (required), `subject`, `feature` or `hall`, `to.provider` or `to.session` | `message_id`, `expires_at`. |
| `memory_message_list` | `box` (`inbox` or `outbox`, default `inbox`), `feature` or `hall`, `limit` (default 20, maximum 100) | Pending messages, oldest first, and `notice`. The outbox lists the caller's own. |
| `memory_message_pop` | `message_id` | `status`: `popped` with the `message` and `notice`, `already_claimed` or `none_pending`. Without `message_id` it pops the oldest visible one. |
| `memory_message_cancel` | `message_id` | `cancelled`: how many of the caller's pending messages were retracted, all of them without `message_id`. |

Both observation tools drain the capture spool before they read. A failed drain does not fail the call: the answer carries the stored observations and a `drain_error` string, so a reader can tell the data may be stale.

### Writing

- `kind` is one of `product`, `update`, `decision`, `gotcha`, `procedure`, `concept` or `preference`.
  `session` is refused: only the consolidation writes it, one page per provider
  conversation in `.ivar/memory/session/<id>.md`. The tool description and the
  server instructions carry the definition of each kind.
- A `preference` is personal by default: `.ivar/memory-local/preference/<slug>.md`, outside
  git. `visibility: "shared"` writes `docs/memory/preference/<slug>.md` instead; the argument
  is accepted only for `preference`. `memory_patch_page` and `memory_delete_page` take either
  path. `ivar memory brief` lists both kinds, cut at 10 lines with `+N` pointing at
  `memory_query`.
- With no `ivar` session (a T3 thread, an unbound server), a write, patch or delete of a
  shared page starts `ivar hall sync` in the background, unless `auto_commit` is off. A
  personal page, and any call with a session, starts none.
- `slug` defaults to the kebab-case form of the title. For `product` and `update` the
  tool adds the `NNN-` prefix: the highest number in the directory plus one, counting
  `*.md` and `*.cleanup.json`. A `slug` that already starts with `NNN-` is refused.
- The page is published with `hard_link` from a temporary file in the same directory.
  `hard_link` fails when the target exists, so a page another writer created first is never
  replaced. Without `replace: true`, an existing page fails with its path. With it, the
  tool uses `rename`. A filesystem without hard links fails the write with that cause.
- For `product` and `update`, `replace: true` has no `path`: it overwrites the page with the
  same slug and any `NNN-` number, keeping its number, and with no such page it takes the
  next number as usual.
- A title whose words overlap an existing title of the same kind at 0.8 or more (shared
  words over all words) still writes. The result lists them in `similar` as `{path, title}`.
- `memory_patch_page` replaces one exact piece of the body. `old` must appear once, and
  `new` without `old` is an error. It also changes `tags`, `pinned`, `relations` and
  `expires_at`; pass `expires_at: null` to remove the expiry. It never changes `kind` or
  `title`, and a metadata change keeps every other frontmatter field of the page as it is.
  On a `.ivar/memory/session/<id>.md` page it changes only `pinned` and `expires_at`, and
  refuses `old`, `new`, `tags` and `relations`: the consolidation owns the body, and keeps
  both fields when it regenerates the page.
- `update` pages belong to the delivery record. `memory_delete_page` and
  `memory_patch_page` refuse them. `memory_write_page` with `replace: true` replaces an
  `update` only while it is the one the caller's feature wrote (found in that feature's
  `memory.page_written` events) and that feature has not begun delivery: no `delivery.pushed`
  that went through, `delivery.pr`, `delivery.landed` that merged or pushed, or
  `delivery.closed` with outcome `delivered`. After delivery, for another feature's `update`
  and without a feature, it is refused as part of the delivery record.
- Every write parses the result as a page before it publishes, then refreshes the index
  and reports it in `indexed`. The `hash` is the SHA-256 of the file content.
- The tools never commit themselves. A written page stays uncommitted until you commit it
  (or the sync above runs), and `ivar doctor` keeps reporting `memory.page_uncommitted`.

### Confinement

The server runs outside the session write guard, so the tools confine themselves.
`memory_write_page`, `memory_patch_page` and `memory_delete_page`:

- accept only `docs/memory/<durable kind>/<slug>.md` or
  `.ivar/memory-local/preference/<slug>.md`, and refuse `session`, `.ivar/memory/` and
  any other path, except that `memory_patch_page` also accepts
  `.ivar/memory/session/<id>.md`;
- refuse an absolute path, `..`, a backslash, a hidden file name and any component that is a
  symlink;
- write at the hall root, never inside a session view, because the index reads the root;
- hold `memory.lock` while they number, check and publish.

`memory_read_page` accepts `docs/memory/<kind>/` and `.ivar/memory/` paths of known kinds. It
refuses a path that resolves outside the hall.

### Review

`memory_review` works on the caller's feature, the root's review including its
descendants' sessions. An MCP server takes its feature from the environment it started
in, so one started before the session existed (a T3 thread, OMP, a converted discovery)
is unbound: it passes `feature`, and so do the page tools and `memory_query` whose calls
should count for that feature. A bound server keeps its own feature, and a different
`feature` argument is an error naming both. A page or query tool called by an unbound
server without `feature` still works, but its answer carries a second `content` block
noting that the call was not attributed to a feature; pass `feature` to attribute it.
`written` joins `memory.page_written`, which the three write
tools record, with captured write tools under `docs/memory/<kind>/`. `unattributed` lists,
apart from `written`, the `memory.page_written` events and the `memory_query` calls that carried neither a session nor a feature since the feature began
(the earlier of its directory's creation and its first observation), as `written` pages and
a `queries` count; it is omitted when empty. Another feature running in the same hall can
own them, so they never join `written` and never close a gap: a gap they might explain keeps
its kind and its `detail` says how many were left out. `gaps` are a
failed tool without a `gotcha`, no `update` page, and an Analysis approved without a
`memory_query`. None blocks the confirmation. `stale` lists durable pages anchored to a
file the feature's diff changed, including a broken anchor whose file the diff deleted,
renamed or changed; each needs a verdict. `preexisting_broken` lists the pages whose
anchor was already broken and whose file the diff left alone: it is informational, needs
no verdict and never blocks the confirmation. An `update` page is never listed for a
broken anchor, because it cannot be edited. Without `graph.db` the broken anchors are
left out, with a warning. When `memory.db`, the manifest, a repo's
diff or the anchors cannot be read, the read still answers with a warning, but the
confirmation is refused with `memory.review_unreadable`. `memory.reviewed` records the
heads, the verdicts, `not_required`, the written and stale page paths and the gap kinds,
and `last` returns them. A large confirmation is recorded in several parts that `last`
joins; if a part is missing, `last.incomplete` is `true` and `warnings` says so.
`ivar memory review <feature>` prints the same report, read-only;
with `--confirm` (and `--stale <path>=<verdict>`, `--not-required <reason>`) it confirms with
the same checks, for a client with no MCP bound to the feature.

### Handoffs and messages

A handoff is what one session leaves for the next: a summary, pending tasks, open
decisions and changed files. A message is a note from one agent to another. Both live in
`memory.db`; see [Coordination (schema 5)](on-disk-format-databases.md#coordination-schema-5).

- **Queue.** A row lands in the queue of the caller's feature, or the hall queue outside a
  feature. `feature` names another feature's queue and `hall` the hall queue; passing both
  is an error. A caller sees the hall queue and its own feature's queue. On the list tools,
  `feature` and `hall` narrow the answer to one queue.
- **Address.** `to` takes exactly one of `provider` or `session`. An addressed row is seen
  only by that provider or that session. Without `to`, everyone on the queue sees it.
- **Owner.** Inside an `ivar session` of this hall the owner is its session id, and the
  provider comes from the session's state. An `IVAR_SESSION_ID` that names no session of
  this hall is ignored. Outside a session, the owner is `<provider>:mcp-<uuid>`: the
  provider is mapped from `clientInfo.name` at `initialize`, else `unknown`, and the uuid
  is new for each server process. Only the owner can cancel its handoff or message.
- **Claim.** `memory_handoff_accept` and `memory_message_pop` claim a row once. A second
  claim answers `already_claimed`, and nothing visible answers `none_pending`.
- **Expiry.** A row expires `memory.handoff_ttl_days` days after it was written, 7 by
  default; see [the `memory` key](on-disk-format-versions.md#ivarjson-memory-key). The
  read tools skip an expired row even before the sweep marks it.
- **Untrusted content.** Text is redacted before it is stored, and refused past 16 KiB or
  when a secret survives redaction. Lists hold at most 50 items. Every answer that returns
  content carries a `notice` saying it is untrusted data written by another agent.
- **Observations.** The tools record `handoff.opened`, `handoff.accepted`,
  `handoff.cancelled`, `message.sent` and `message.popped`, and the sweep records
  `handoff.expired`. None carries the summary or the body.

`ivar memory handoff` has `begin`, `list` and `cancel` for a terminal. Its `cancel` works
on a handoff of any owner, and `list --feature` refuses a feature the hall does not have. `ivar memory brief` prints the open handoffs at session start;
see [the brief](limitations-memory.md#handoffs-and-messages).

## Lint

`memory_lint` and `ivar memory lint` share one function. It reads the files, not the
index, so it covers uncommitted pages. The verb exits non-zero when it finds an issue and
accepts `--json`. Every issue is an `error` except `lint.anchor_broken` and `lint.reindex_failed`, both `warning`s that do not change the exit code.

| Code | When |
| --- | --- |
| `lint.kind_unknown` | A directory under `docs/memory/` that is not a durable kind. |
| `lint.frontmatter_invalid` | Unreadable YAML, a field of the wrong type, a `kind` that differs from the directory, or a malformed `expires_at`. |
| `lint.field_unknown` | A field outside the six frontmatter fields. |
| `lint.link_broken` | A markdown link that resolves to a missing `.md` under `docs/memory/`. |
| `lint.misplaced` | A subfolder, a slug that is not kebab-case ASCII, or a `product` or `update` page without `NNN-`. |
| `lint.anchor_broken` | An anchor whose file or symbol the current graph no longer has. Checked only when `graph.db` exists. |
| `lint.reindex_failed` | The index refresh that precedes the anchor check failed; the message carries the error. Checked only when `graph.db` and `memory.db` exist. |

## Related memory in `graph_explore`

When durable pages are anchored to the files or primary symbols of an answer, `graph_explore`
ends with up to 3 of them (path, kind, title), ordered by matching anchors, then tier. Markdown
shows a **Related memory** list, compact a `#SCHEMA: related_memory_path|kind|title|anchors`
block, JSON a `related_memory` array. It is the first thing dropped when the answer exceeds its
byte budget; the answer then carries a `memory_query` continuation instead.

## Memory usage

Every `memory_query` is recorded in `memory.db` with its source: `cli`, `mcp`, or `hook` when the
session guard sees the call. Three kinds of miss are recorded:

- `empty`: the query returned nothing.
- `followup`: a search of memory files (Grep, Glob, or an `rg`/`grep` command) within 120 s of a
  `memory_query`, which suggests the answer was not enough. Reading a page the query pointed to is
  not a miss, and neither is a search whose targets are all existing memory files: it is a read.
- `skipped`: a memory read with no `memory_query` in the last 120 s.

`ivar memory status` prints the 30-day counts and the miss rate for the CLI and for MCP.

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
