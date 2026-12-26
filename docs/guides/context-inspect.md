# Reading `ivar context inspect`

`ivar context inspect` inventories the context a session starts with. It reads
local files by default. Use `--save` to write a snapshot. See the
[`ivar context` command reference](../reference/commands/context.md).

## Provider support

`ivar context inspect`, `ivar doctor` and `ivar context report` show context
capabilities as `verified`, `partial`, `unknown` or `unsupported`. Telemetry
lists the harness version against which the importer was verified. The model
used for the estimate or reported by the harness is separate from the harness
and the opt-in OmniRouter gateway.

OpenCode and OMP sessions return `context.unsupported` for inventory and session
telemetry. Start a Claude Code or Codex session to use those commands. T3 can
host either harness. The inventory and doctor list both T3 backends, and the
session report shows the harness that produced the log. Outside a session, the
inventory lists every available provider and is refused only when none of them
supports it. MCP filter and native
agent declarations describe the harness support planned for M2.

## What it counts

Every source belongs to one class.

| Class | What lands there |
| --- | --- |
| `policy` | `ivar:policy` blocks in `HALL.md`. Never cut. |
| `instruction` | the rest of `HALL.md` and what it `@import`s, the provider aliases, repo `AGENTS.md`/`CLAUDE.md` and what they `@import`. What `HALL.md` imports is loaded at session start, even when the line sits in an `ivar:policy` block. Repo files are loaded on use, not at session start. |
| `skill` | hall and repo skills, as two parts: the catalog entry that is always loaded and the body loaded on use |
| `tool_schema` | One source per MCP server declared in `ivar.json`. Catalog cost is `unknown` by default. |
| `memory` | the memory brief injected at session start |
| `injected` | harness hooks and settings |
| `external` | user-level instruction files (`~/.claude/CLAUDE.md`, `~/.codex/AGENTS.md`) and what they `@import`, user-level skills, plugin skills and instruction files in directories above the hall |

A provider alias that is a copy of `HALL.md` is listed as its own source with
`derived_from`. It is not counted twice, and the possible double delivery stays
visible.

A skill installed in several providers' directories, in a repo or in the user's
home, counts once.

Plugin skills count only for plugins the harness loads: installs that
`enabledPlugins` turns on, and plugins synced from the account. A marketplace
clone is a catalog, so it is left out.

The target is the session the working directory belongs to. In a feature
session, promoted repos are read from the feature's worktrees.

## Files several repos share

The hall, a repo or your user's home can reach the same file on disk, by an
`@import`, by a chain of imports or by a link. Each scope that loads it lists
it, with its own id. A file reached twice within one scope is listed
once. With `--detail`, the note of a source that is the same file as another
reads `same file as <id>`; a separate file with the same content reads
`copy of <id>`.

An instruction file counts once, because a harness loads it once. The source
that counts is the first one loaded at session start, or else the first one in
inventory order; the others name it in `derived_from` and are not in the totals.
`context.size` and `context.scope_overlap` still check it in every scope that
loads it.

A skill counts in each repo, because a session gets one catalog entry per repo
for it, as it does for a copied one. Using it through one path counts as use of
all of them, and so does a `SessionStart` hook that names one path.

A shared file is not a `context.duplicate`: there is one text to edit.

## Totals per repo

After the table of classes, `ivar context inspect` prints one row per repo, the
heaviest first:

| Column | What it holds |
| --- | --- |
| `REPO` | the repo |
| `SOURCES` | its sources; a skill copied into several directories counts once |
| `BYTES`, `TOKENS` | what is loaded up front: the catalog entries of its skills |
| `ON USE (BYTES)` | its instruction files and skill bodies |
| `SHARED (BYTES)` | the part of `BYTES` and `ON USE (BYTES)` that is a file another scope also lists |

A file that several repos share is in the row of each repo that uses it, so the
rows can add up to more than the totals of the hall. `--class` limits both
tables. A hall whose repos have no sources has no such table. `--json` holds the
same rows in `by_repo`, and omits the key when there are none.

## MCP catalog cost

Run `ivar context inspect --live-mcp --class tool_schema --json` to start the
configured local servers or contact their HTTP endpoints. Each server has a
five-second transport timeout. Ivar calls `tools/list` and reports each tool
name and the byte size of its compact JSON definition. The protocol envelope
is excluded from the measurement. Exports include secret key names only.
A server that ivar proxies (an HTTP server with `oauth`) is measured with the
token the hall keeps; without a usable one it stays unknown, is not contacted,
and the finding says to run `ivar mcp auth <server>`. The token never appears
in the output, and an expired one is refreshed, which can rewrite the hall's token file.
Failed or timed-out catalogs keep unknown cost and report
`context.measurement_gap`. Totals sum the measured sources.

The hall's [`context_inspect` MCP tool](../reference/mcp-tools.md#context-inventory)
provides paginated access to the static inventory.

## Gateway usage

A hall that routes models through a local OmniRouter can opt in with
`"context": { "gateway": "omnirouter" }` in `ivar.json`; `path` overrides the
default database, `~/.omniroute/storage.sqlite`. Off by default: without it ivar
never opens that file. `ivar context report` and the drain after a session then
read the database in read-only mode and store, per OmniRouter session and model,
token counts and ids. Verified against OmniRouter 16.4.2. Account labels, keys and
call logs are never read.

These totals are `partial — opt-in, unattributed totals`: OmniRouter exposes no id
that links its sessions to an `ivar` session, and ivar correlates by id only, so no
row carries an `ivar` session id and ivar sends no `x-ivar-session` header.
The counts come from the provider's tokenizer. They are labelled `provider` and
are never to be compared with the `o200k` estimates of an inventory. The report
names the model the gateway routed to. A missing database is reported, never
fatal; a missing table or column raises `context.measurement_gap` in
`ivar doctor` and imports nothing.

## How to read a number

Totals cover what loads when the session starts. Skill bodies load on use and
are reported apart.

Bytes are exact. Tokens are always a range with the method that made them and the
factors version, because ivar embeds a tokenizer and never calls a network
service. For Anthropic and local models the range is an estimate scaled from
`o200k_base` and is uncalibrated; see [token calibration](token-calibration.md)
and [ADR 0015](../adr/0015-embedded-tokenizer-with-calibrated-ranges.md). Two
numbers made with different methods or factors versions are not comparable.

## Snapshots

`ivar context inspect --save <name>` keeps the inventory until you delete it.
`ivar session start` keeps one for the session, for 30 days. A snapshot holds
ids, hashes, sizes and counts, never content
([ADR 0014](../adr/0014-context-data-lives-in-memory-db.md)).

`ivar context diff <a> <b>` takes snapshot names or session ids and lists the
sources added, removed and changed. Bytes always compare. Tokens counted with
another method or factors version are `incomparable`, unless a snapshot already
counted the same content on the newer basis.

`ivar context forget` deletes everything the module stores, and
`--snapshot <name>` one snapshot.

## Session usage

ivar reads the token counts Claude Code and Codex write to their own logs,
including Codex hosted by T3. The memory drain imports a session when it takes a
new prompt or ends, and `ivar context report [<session>]` imports before it
shows. Only counts, ids and model names are stored, never a prompt, an output or
a header.

- **Observed** is every input token of a request, cached ones included.
- **Attributed** is what the snapshot of the same ivar session says it loaded.
  A session with no snapshot, and every subagent, attributes nothing. Nothing is
  matched by time.
- **Cost** is the harness's own figure when it logs one. Otherwise it comes from
  a price table built into the binary, which covers Claude models only; other
  models cost `unknown`. `ivar doctor` warns when the table is over 90 days old.
- A value a harness does not report reads `unknown`. Latency is deferred.

Retries that returned no usage are in no log, so they are not counted. Codex
repeats `token_count` events, so requests are counted by `response_id`.

`"context": {"telemetry": false}` in `ivar.json` turns the import off, and
`ivar context forget --telemetry` deletes what was imported.

## Diagnosing with `ivar doctor`

`ivar doctor` turns the inventory into `context.*` findings: size against the limit a provider
declares (Codex truncates instructions at 32 KiB; a provider that declares none gets a
`context.measurement_gap`, never a guessed number), duplicates, broken references, links that
leave the roots, data written as commands, an advisory budget and drift of generated files.
Budgets and suppressions are set in `ivar.json`, and `--since` shows what changed between runs;
see [doctor findings](../reference/doctor-findings.md#context-findings-suppressions-and-history).

## Deferring an instruction on demand

A non-policy instruction leaves the initial context only by your recorded
decision. ivar never defers on its own. Add the decision to a profile in
`ivar.json` or `.ivar/local.json`, under `on_demand`:

```json
{ "context": { "profiles": { "lean": { "on_demand": [{
  "source": "instruction:HALL.md#L12-30",
  "version": "9f2c1d0ab4e7",
  "decided_by": "ana",
  "decided_at": "2026-12-09",
  "reason": "style rules are rarely needed"
}] } } } }
```

- `source` is the id `ivar context inspect --detail` prints. Only
  `instruction:` ids of `HALL.md` regions are deferred; the rest of the hall is
  loaded as before.
- A file `HALL.md` imports (`instruction:HALL.md@…`) cannot be deferred or
  named in `sources`: both are refused with `profile.unknown_source`. Defer the
  region that holds its `@` line. `ivar context suggest` lists the file as
  deferred when every `@` line that reaches it is deferred, and as required when
  one is in an `ivar:policy` block.
- `version` is the sha256 of that region, or its first 12 to 64 hex digits. A
  region that changed since is loaded in full and `context.deferral_skipped`
  says so, because the decision was about other text.
- `decided_by`, `decided_at` and `reason` are required. Layers only add
  deferrals; the local layer cannot remove the hall's.
- `policy` is never deferred: a `policy:` id, or a region that holds policy, is
  refused with `profile.defers_policy` before a session starts.

A session started under the profile (`ivar session start --profile lean`) gets
a stub where the region was: its id, path, size and reason. The agent opens it
with `context_inspect`, passing the stub id as `source_id`. The answer carries
the content with `trust: data`, in pages of up to 16,000 bytes; pass
`next_cursor` as `cursor` for the next one. Opening reads only the hall's own
inventory, takes no path and changes no permission.

## Sharing an export

`--json` holds ids relative to the hall, repo or home, 12-character hashes and
no content or absolute path. `--full` adds paths and full hashes, and warns.

## What it cannot see

The harness system prompt and the harness's native tools are listed under
"Not covered", and the remainder no source explains is `unattributed: unknown`.
Neither is ever reported as zero.

## Limits

The walk reads only inside closed roots: the hall, the worktrees the target sees
and the user's home. An instruction file in a parent directory is read only in
place. A symlink or path that leaves them is skipped, a file over
1 MiB is listed but not tokenized, `@import` is followed four levels
(an `@` line in a fenced code block is not an import), and
cycles are cut. Anything skipped is listed under "Left out" and the result is
marked partial.

See the [M1 inspection benchmark](context-inspect-benchmark.md) for synthetic
hall measurements by size and the procedure to reproduce them.
