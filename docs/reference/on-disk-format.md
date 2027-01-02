# On-disk format

`ivar` keeps everything it knows in files, on purpose. This page is the contract
for those files: what is committed, what is local, and what happens when the
format changes.

## The promise

> **There will never be a hall you cannot open.**

That is one sentence and it is narrower than it looks. It does **not** say the
format will not change — at `0.x` it will. It says two things:

- Every version that changes the format ships the migration for it.
- **The migration chain is never pruned.** It always starts at the beginning, so a
  hall written by any past version still opens with any later one.

A version *newer* than your binary is the one case `ivar` refuses outright. It
names both versions, tells you to upgrade, and **does not touch the file**. A
half-understood state file is worse than no state file.

## What lives where

```
<hall>/
  ivar.json                     committed    the hall's identity and its repos
  HALL.md                       committed    the canonical standing instructions
  CLAUDE.md AGENTS.md           committed    provider root aliases — relative
                                             symlinks to HALL.md (CLAUDE.md for Claude
                                             Code; AGENTS.md for OpenCode, OMP and Codex)
  .ivar/skills/                 committed    skills the team shares
  .ivar/skills-local/           local        personal skills, plus disabled.json (skills you turned off)
  .ivar/skills-staging/         local        where a skill from GitHub is put together before it takes its place
  .ivar/scripts/                committed    scripts the team shares (`.sh`, `.py`); `ivar` only reads them
  .ivar/scripts-local/          local        personal scripts, same format
  .ivar/setups/<repo>.sh        committed    per-repo worktree bootstrap
  .ivar/setups/<repo>.session.sh committed   per-repo session hook
  agents/<name>.md              committed    scheduled agent definitions (recurring, or an Agent Task with `at:`)
  agents/done/<name>.<at>.md    committed    concluded Agent Tasks, moved here by `ivar` (never overwritten)
  .ivar/agents/                 local        agent run receipts, run locks and host agents' state
  .ivar/agents/state/<agent>/<tool>/ local   a host agent's private copy of the tool's login, mode 700
  .ivar/secrets/agents.env      local        agent secrets, NAME=value, mode 600
  .ivar/secrets/                local        secret material (hand-maintained files, mcp.env, mcp-tokens/, mcp-clients/)
  .ivar/secrets/mcp-tokens/     local        one token file per MCP server, mode 600
  .ivar/secrets/mcp-clients/    local        this machine's OAuth client per MCP server, mode 600
  .ivar/graph.db                local        codebase dependency graph and text FTS index (derived)
  .ivar/graph.lock              local        graph index writer lock
  .ivar/memory.db               local        hall memory (primary data; only `ivar memory clean` deletes it)
  .ivar/memory.lock             local        memory database writer lock
  .ivar/context/mcp-health/     local        last HTTP `tools/call` outcome per MCP server (`<sha256 of name>.json`, mode 600, no payload)
  .ivar/context/graph-hint/     local        one empty file per agent outside a session that needs no graph hint, pruned after 7 days
  .ivar/context/preferences/    local        what each agent outside a session was told of the preferences, pruned after 7 days
  .ivar/graph-watch.lock        local        graph watcher leader lease (pid)
  .ivar/spool/memory/           local        capture spool: <key>.jsonl (key `delivery` for delivery events), <key>.<nanos>.draining, <key>.dropped, _drain.json, _sweep.json, _consolidate.json
  .ivar/repos/                  local        bare clones and worktrees
  .ivar/features/               local        promotion records, Run Receipts, working docs
  .ivar/workflow/               local        provider cooldowns shared by every run on this machine (`state.json`, `state.lock`); never in a feature snapshot
  .ivar/features/<f>/remote.json local      snapshot and branch tips this machine last pushed or pulled
  .ivar/sessions/               local        discovery-session view dirs
  .claude/commands/ivar-*.md    local        derived workflow commands (Claude Code)
  .opencode/commands/ivar-*.md  local        derived workflow commands (OpenCode)
  .omp/commands/ivar-*.md       local        derived workflow commands (OMP)
  .claude/skills/               local        derived shipped skills (Claude Code, when listed)
  .opencode/skills/             local        derived shipped skills (OpenCode, when listed)
  .omp/skills/                  local        derived shipped skills (OMP, when listed)
  .agents/skills/               local        derived shipped skills (Codex, when listed)
  .tmp/                         local        scratch files for agents and scripts at the hall root
  .omp/mcp.json                 local        derived MCP configuration (OMP)
  .codex/config.toml            local        derived MCP configuration (Codex, `[mcp_servers.<hall>-<name>]`)
  .codex/hooks.json             local        derived guard, brief and capture hooks (Codex)
```

"Committed" means it belongs in your hall's git history and your teammates get it
on `git pull`. "Local" means it is gitignored, belongs to one machine, and is
reproducible — deleting it costs you a re-clone, never work.

`ivar agent sync` also writes systemd user units outside the hall, in
`$XDG_CONFIG_HOME/systemd/user` (else `~/.config/systemd/user`), named
`ivar-agent-<hall-hash>-<agent>.service` and `.timer`. They are local and
regenerated by every sync.

### `HALL.md` and the provider aliases

`HALL.md` is the **only editable, committed source** of the hall's standing
instructions. It belongs to the user; `ivar` owns exactly the bytes between its
`<!-- ivar:managed:start -->` and `<!-- ivar:managed:end -->` markers, plus the
`/ivar-relations` region's own markers (managed by that workflow, never by
Each enabled provider's root alias — `CLAUDE.md` for Claude Code,
`AGENTS.md` for OpenCode, OMP and Codex — is a committed **relative symlink to `HALL.md`**.
OpenCode, OMP and Codex share `AGENTS.md`; if several are configured, the single
physical alias is jointly owned and remains as long as any of them is active.
Aliases are never sources and never workflow edit targets.

- `ivar init` creates `HALL.md` and the first provider's alias; `ivar provider
  add` creates the new provider's alias; `ivar sync` repairs the topology.
- An enabled provider whose alias is a **regular file** is never overwritten —
  `ivar sync` reports an adoption warning and preserves it byte for byte until
  a human consolidates its instructions into `HALL.md` and removes it.
- A provider **absent** from `providers.available` has its alias path entirely
  managed by `ivar`: the next `sync` removes whatever is there, including a
  regular file. This is deliberately destructive — never remove `HALL.md`.
- `t3` hosts Claude Code inside T3 Code, so it is accepted only while `claude-code` is listed too.

Session view dirs also carry a provider-native instruction file, but that file
is **derived** from `HALL.md` (canonical content, plus the session bootstrap
for feature sessions, plus a generated `## Repository instructions` section
pointing at each linked repo's own instruction file), lives in the ephemeral
view dir, and is never committed. Which repo instruction files each agent has
already received is recorded under `<view>/<config dir>/ivar/instructions/`
(`<agent>.json`, plus short-lived `<call>.ctx` and `<call>.ctx.lock` files for
Claude Code's slices); that state is ephemeral too and dies with the view dir. Beside it,
`<view>/<config dir>/ivar/graph-hint/` holds one empty file per agent that needs no graph hint.

The `ivar-*.md` workflow commands under each provider's command directory
(`.claude/commands/`, `.opencode/commands/`, `.omp/commands/`; Codex has none, because it reads
prompts only from `$CODEX_HOME/prompts` and its workflows arrive as skills), MCP documents
(`.mcp.json`, `opencode.json`, `.omp/mcp.json`, `.codex/config.toml`), and guard artifacts
(`.claude/settings.json`, `.opencode/plugins/ivar.js`, `.omp/hooks/pre/ivar.js`,
`.codex/hooks.json`, which also holds Codex's capture hooks) are
local derived state: `ivar init`, `ivar provider add`, and
`ivar sync` recreate or repair them from the binary, so they are never
committed and never hand-edited. Every *other* file in those directories is
yours and is never changed.

`.mcp.json`, `opencode.json` and `.omp/mcp.json` are shared with you. `ivar`
owns only the server entries named `<hall>-…` that run `ivar`, or that match the
server `ivar.json` declares under that name in `url` or `command`, `args` and
environment, with no `headers`. It replaces and removes only those. If one of
your servers has a name the hall needs, that file is left as it is
(`harness.mcp_server_conflict`) and the other providers are still written:
rename yours, then run `ivar sync`.

`.ivar/secrets/` is local for a reason worth stating: the hall's `.gitignore`
excludes `.ivar/*` and negates only the committed children, so anything else
under `.ivar/` is ignored by construction. A secrets directory that depended on
someone remembering to add a line is a secrets directory that eventually leaks.
General files under `.ivar/secrets/` are maintained by hand; Ivar manages one
token file per MCP server in `.ivar/secrets/mcp-tokens/` and this machine's
OAuth client per server in `.ivar/secrets/mcp-clients/<server>.json`
(`server_url`, `client_id`, `client_secret`, `auth_mode`), all owner-only
(`0600` on Unix). A client serves only the `server_url` it was registered for;
a file without one, or for another URL, is not reused.
A client issued with a secret is per machine and never reaches `ivar.json`;
`ivar.json` keeps only public clients, as the server's `oauth` block. An older
hall's `oauth` block may still name a secret kept in `.ivar/secrets/mcp.env`;
the next `ivar sync` or `ivar mcp auth` on a machine holding that secret moves
the client to `mcp-clients/`. No token is written to `ivar.json` or a provider
config, and one is sent only to the URL it was issued for.

`ivar.json` is deliberately **not** inside `.ivar/`. It is the file a reviewer
reads in a pull request, so it stays visible at the root.

## Run Receipt history

Execution state is local under `.ivar/features/<feature>/execution/`:

```
execution/
  run.json                         current Run Receipt, when one exists
  archive/runs/<run-id>.json       immutable terminal Run Receipts
  archive/boards/<hash>.json       immutable legacy execution evidence
```

`run.json` is the feature's single-Run lock only while its status is `active`,
`blocked`, or `diverged`. A terminal receipt is moved whole to `archive/runs/`
and `run.json` is removed, making room for the next Run. `ivar feature close`
preserves this directory and refuses while a non-terminal receipt holds the
lock.

A receipt (schema version 3) contains the approved plan fingerprint, the
execution `mode` (`default` or `goal`), an immutable baseline snapshot,
coordinator session/provider lineage (with the T3 Code thread, `t3_thread`,
of each coordinator that ran in one), checkpoints — including wave progress
and `mode-changed` entries, which carry `mode_from` and `mode_to` — a
structured report when supplied, and exact final snapshot evidence. It is an
audit record, not a provider transcript, subagent registry, or scheduler
state.

A schema version 1 receipt, current or archived, is migrated on read: Ivar
adds `"mode": "default"`. A version 2 receipt gains nothing: its coordinators
have no `t3_thread`. Either is rewritten at the current version. A receipt newer
than this binary understands is refused.

Older local execution records are migrated on read. Ivar archives the original
legacy record under `archive/boards/` and creates a provider-neutral receipt. A
legacy completed record retains its known outcome; a legacy non-terminal record
becomes `interrupted`, because its prior coordination state cannot be resumed.
The migration is local, restartable, and never changes a repository or remote.

## Feature snapshots

`ivar feature push <feature>` commits a feature's portable files to
`refs/ivar/features/<feature>` on the hall's remote, never to the hall's `main`
([ADR-0013](../adr/0013-feature-snapshots-travel-on-a-hall-ref.md)). The files
are `feature.json`, `discovery.md`, `requirements.md`, `analysis.md`,
`plan.md`, `tasks/`, `planning/approvals.json`, `planning/linear.json`
([planned in Linear](../guides/linear.md#the-link-on-disk)), `execution/` and
`review/comments.json`, with no `*.lock` file. Each push of changed files adds
a commit on top of the last one. `remote.json` (version 1, local, never in the
snapshot) records the snapshot, its tree and each repo branch tip this machine
last pushed or pulled, and push and pull lease on it.
`ivar feature pull <feature>` rewrites the Run Receipt's `plan_path` and
baseline worktrees for the hall it runs in.

## Agent run receipts (`.ivar/agents/runs/<agent>/<run-id>.json`)

Local, `Policy::Local`, `version: 1`. Fields: `run_id`, `agent`, `trigger`
(`schedule`|`manual`), `started_at`, `ended_at`, `scheduled_at` (an Agent Task's
`at`), `outcome`, `exit_code`,
`output` (secrets redacted), `diff`, `cost_usd`, `delivery_fingerprint`,
`delivery_error`, `notify_error`, `feedback` (`rating`, `comment`,
`recorded_at`). Absent optional fields are omitted. See
[Scheduled agents](../guides/scheduled-agents.md).

## Current agent run (`.ivar/agents/current/<agent>.json`)

Local, unversioned, and present only while a run holds the agent's lock (or after
the run died). Fields: `run_id`, `trigger`, `started_at`, `pid` (the process that
holds the lock) and `pid_start` (that process's start time, where the platform
reports one). `ivar agent status` shows `running` only when the process is alive.

## Two migration policies

The split matters, and it is not a detail.

| | local state | `ivar.json` |
| --- | --- | --- |
| when read at an older version | migrates, and saves the migrated form | reads fine, saves nothing |
| when written | always current | refuses if the file on disk is older |
| how it moves forward | by itself, silently | `ivar migrate`, run by you |

### Why `ivar.json` never migrates itself

It is committed and shared. If upgrading `ivar` quietly rewrote it, that rewrite
becomes a commit — and a teammate still on the older binary would then refuse your
commit as "a version I do not understand".

One person's upgrade would break someone else's checkout. So migrating a shared
file is a **team event**, and a human decides when it happens:

```sh
ivar migrate          # shows what would change, then asks
```

Local state has no such problem. Nobody reviews it, nobody shares it, and it
migrates without telling you because there is nothing useful to say.

## Current versions

The version each file carries today, and what changed at each version, are in
[Current versions](on-disk-format-versions.md).

## Memory pages

The markdown pages the hall memory indexes are described in
[Memory pages](on-disk-format-pages.md).

## Databases

The SQLite files under `.ivar/` are described in
[Databases](on-disk-format-databases.md).

## Global skills

Global skills belong to a person and live in the home directory, outside every hall. See the [global skills on-disk format](on-disk-format-global.md) for the files and their contract.

## Strictness

Config parsing is strict. An unknown key in `ivar.json` is a **hard error naming
the key**, not a warning and not silence.

This is on purpose, and it is the one place `ivar` is deliberately less forgiving
than it could be. `ivar.json` is hand-edited by people. Silently ignoring a typo
is how a team ends up with a setting that has never done anything, and nobody
finds out for months.

## Reading it yourself

Everything here is JSON or Markdown, written with sorted keys, two-space indent
and Unix line endings — so `jq` works, `git diff` is readable, and a diff only
appears when something actually changed.

There is no database, no cache you need to know about, and no format that needs
`ivar` to read it. That is the point: if this tool went away tomorrow, your work
is still on disk and still in git.

## Migration and provider translation

The `mcp` entries in `ivar.json` use Ivar's own canonical vocabulary — `http`
and `local` — not the field names a provider native config file uses. Ivar
performs the translation, so the same manifest feeds both Claude Code and
OpenCode.

### Before / after for obsolete spellings

> **Breaking change.** The spellings below are rejected at parse time. Edit
> each one by hand in your committed `ivar.json`, then commit. `ivar migrate`
> does **not** perform transport renames — it advances the file's schema
> version, not its transport vocabulary. The rename is content, not version, so
> it stays a team decision.

| Obsolete in `ivar.json` | Canonical |
|---|---|
| `"type": "stdio"` | `"type": "local"` |
| `"type": "sse"` | `"type": "http"` |
| `"type": "streamable-http"` | `"type": "http"` |
| `"type": "remote"` (OpenCode-native) | `"type": "http"` — `remote` was never a valid Ivar manifest value |

An `http` entry keeps its `url`; a `local` entry keeps its `command`, `args`,
`env`, and `oauth`. Only `type` changes.

### Provider translation table

| Ivar manifest (`type`) | Claude Code | OpenCode | OMP | Codex |
|---|---|---|---|---|
| `http` | `type: "http"` | `type: "remote"` + `url` | `type: "http"` + `url` + an `auth` block | `url` alone; Codex infers streamable HTTP |
| `local` | `type: "stdio"` + `command`/`args`/`env` | `type: "local"` + `command` (array) / `environment` | `type: "stdio"` + `command`/`args`/`env` | `command`/`args`/`env` table, no `type` key |

Every entry, `http` or `local`, is translated as the `local` row, running
`ivar mcp proxy <server>`: the provider's file never holds the server's URL,
command or client.

Each provider entry is keyed by the hall-qualified name `<hall>-<server>`
(see above). The translation is one-to-one on shape: only the spelling and the
key under which env vars are expressed differ.

The `$schema` key `ivar.json` opens with is described in
[Editor schema discovery](on-disk-format-versions.md#editor-schema-discovery).

### Claude approval boundary

Claude Code asks before it starts a server from a project's `.mcp.json`.
Ivar approves exactly the servers it materialised there — the hall-qualified
names of the MCP servers the manifest declares, sorted and derived only from
the manifest — through two paths:

- **The hall's `.claude/settings.json`.** `ivar sync` writes those names into
  `enabledMcpjsonServers`, so `claude` started directly in the hall (outside
  `ivar session start`) does not prompt for them. Ivar owns only the entries
  named `<hall>-…`: every other entry is yours and is kept, entries for
  servers no longer declared are dropped, and the key is removed when nothing
  is left in it. Removing Claude Code from the hall strips the `<hall>-…`
  entries the same way. Claude Code honours this key only in a workspace you
  have trusted.
- **The launch flag.** When Ivar launches a Claude Code session (for
  `session start` and `session start --resume`), it also passes `--settings`
  with an inline `{"enabledMcpjsonServers":[…]}` list holding the same
  names, rebuilt on every launch. When a hall declares no MCP servers, the
  list is present but empty — `{"enabledMcpjsonServers":[]}`.

Ivar never modifies a global Claude Code config and never enables
`enableAllProjectMcpServers`. A server not present in the manifest is never
approved by Ivar.

`session connect` and `session relay` create or re-bind a session without
launching a provider, so neither passes the launch flag.
