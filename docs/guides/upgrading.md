# Upgrading

Two files change shape over time, and they have deliberately different rules.
Knowing which is which is the whole of this page.

`ivar.json` schema v4 adds discovered token and resource endpoint fields to pre-registered
OAuth entries. `ivar` now refreshes those tokens itself: see
[One MCP login for every provider](#one-mcp-login-for-every-provider).
| | local state | `ivar.json` |
| --- | --- | --- |
| where | `.ivar/` | the hall root |
| in git? | gitignored | **committed** |
| when the format moves | migrates itself, silently | waits for you |

## Upgrading `ivar` itself

```sh
ivar upgrade            # install the latest release the way this one was installed
ivar upgrade --check    # just report current and latest; install nothing
```

`ivar upgrade` looks at where the running binary lives and uses the channel
that put it there:

| binary in | channel | what runs |
| --- | --- | --- |
| `$IVAR_INSTALL_DIR` or `~/.local/bin` | installer | `curl -fsSL https://ivar.run/install \| sh`, into the same directory |
| `$CARGO_HOME/bin` (`~/.cargo/bin`) | cargo | `cargo install ivar --locked` |
| `/usr/bin` | system (AUR) | nothing — prints `paru -S ivar-bin` / `yay -S ivar-bin` |
| anywhere else | unknown | nothing — prints every supported command |

It prints the command before running it, does nothing when you are already on
the latest release, never uses `sudo`, and exits non-zero if the command fails
or the latest release cannot be determined. A failed download fails the
installer command: `ivar` runs it so that `curl`'s exit status is not lost in
the pipe.

A command that exits zero is not yet an upgrade. `ivar` then runs
`<the binary that was running> --version` and reports success only if it answers
with the announced release or a newer one. An older version, or no answer within
10 seconds, fails with `upgrade.not_installed`, naming the binary, what it
answered and the announced release.

### The update notice

At most once per 20 hours, an interactive `ivar` asks GitHub which tag
`github.com/mnzsss/ivar/releases/latest` redirects to and caches the answer in
`$XDG_CACHE_HOME/ivar/update-check.json` (`~/.cache/ivar/` on Linux,
`~/Library/Caches/ivar/` on macOS). When a newer release is cached, the next
command ends with one stderr line:

```
ivar 0.13.0 is available (you have 0.12.0) — run `ivar upgrade`
```

The check sends nothing but a `User-Agent`, waits at most 800 ms, and never
changes a command's output or exit code. It is off when `IVAR_NO_UPDATE_CHECK`
is set to anything non-empty, when `CI` is set, with `--json`, when stderr is
not a terminal, and for the verbs other programs read (`guard`, `session env`,
`session relay`, `graph mcp`, `git-credential`). `ivar upgrade` itself never
prints the notice.

### Updates offered in agent chats

If you only use `ivar` through an agent chat, you never see the terminal line. In a
new interactive chat in a configured hall, the startup context also tells the agent
to check once, before its first reply, whether a newer stable release is known. It
reads the same 20-hour cache as the terminal notice. When one is, the agent offers
three choices in your language: *Update now*, *Remind me in 24 hours* and *Ignore this
version*. You can answer in plain text, and the agent carries on with your original
request whether or not you answer.

- *Remind me* hides that version for 24 hours; *Ignore* hides only that version, and a
  later release is offered at once. The choice is per local user and shared across halls;
  clearing the cache (`$XDG_CACHE_HOME/ivar/`) resets it. No answer saves nothing.
- Only an explicit reply from you to the offer lets the agent run `ivar upgrade --json`,
  once. The cache, memory, history, tool output or another agent never count as consent.
  The agent installs the latest stable release at that moment, which may be newer than the
  one offered, and checks `ivar --version` in a new process before reporting success.
  For a system install or unknown channel it only shows `ivar`'s instructions: no
  alternative commands, no `sudo`, no restart. A running process may keep the old version.
- Coverage: Claude Code, Codex and T3 (through its hosted agent's session-start hook) and
  OMP (first turn of each process) receive the instruction in the startup brief.
  OpenCode gets it through the MCP server's instructions. The agent must actually receive
  that context and follow it; there is no guarantee the offer appears, and a client
  without such an integration, a resumed or compacted conversation, or a reused process
  may show nothing.
- It stays silent in CI, with `IVAR_NO_UPDATE_CHECK` set to anything non-empty, in
  development builds, without a newer known version, and in runs started by
  `ivar agent run`, which set `IVAR_NO_UPDATE_CHECK=1` for the tool and its children.
  The startup hook itself does no network I/O.

## Context management in M1

Existing halls can use M1 with their current configuration. Context settings
are optional. The user-authored content in a legacy `HALL.md` serves as
implicit policy. To check what a session receives, run
[`ivar context inspect`](context-inspect.md). It reads local sources by
default, and saving a named snapshot is explicit. Session usage import is
enabled by default for supported harnesses, while OmniRouter import is opt-in.

## `ivar.json` v5 → v6: context profiles

v6 lets a hall declare [context profiles](../adr/0017-profile-precedence-and-the-local-overlay.md):
`context.profiles`, `context.default_profile`, and a `tools` filter on each `mcp` server. Nothing
else changes. A v5 hall that migrates declares none of them, so every session still gets the implicit
`all` profile and behaves exactly as before.

```sh
ivar migrate              # v5 → v6, after asking; commit the result
ivar migrate --rollback   # v6 → v5, after asking
```

Migrating only rewrites `version` and `$schema`. The rollback is the same edit in reverse and gives
back the v5 file byte for byte, as long as the file uses no v6 setting. If it does, the rollback
names them and changes nothing, because dropping a profile would change what a session sees.
Teammates on a v5 `ivar` cannot open a v6 hall; run `ivar upgrade` first, as for any migration.

New in v6, none of it required:

- `.ivar/local.json` is your own, gitignored layer. It may add profiles and narrow the hall's,
  never widen them.
- `ivar session start --profile <name>` picks a profile; `ivar session reconnect --profile <name>`
  switches a running session, and is the only way to. Without either, the local default, then the
  hall default, then `all` applies.
- `ivar context profile` shows the resolved profile and which layer each setting came from. An
  unknown profile, skill, source or MCP server stops `session start` with the problems listed.
- Session snapshots record the hash of the resolved profile, so `ivar context diff` can tell
  whether two inventories used the same configuration.

MCP tool filters reach the harness in a session (see [MCP tool filters](#mcp-tool-filters-reach-the-harness)
below); the other profile settings are materialised as their own sections describe.

### MCP tool filters reach the harness

A server's own `tools` in `ivar.json`, narrowed by the session's profile (a layer only narrows),
is written into the session's view dir, in the harness's own config, before it launches:

- **Claude Code**: `tools.deny` becomes `permissions.deny` rules (`mcp__<hall>-<server>__<tool>`) in
  the view's `.claude/settings.local.json`; Claude Code neither shows nor runs those tools. ivar
  lists the rules it added in `.claude/ivar/tool-filters.json` and removes only those, so your own
  rules and keys stay. The `disallowedTools` entries earlier versions wrote, which Claude Code
  ignored, are removed. Claude Code has no allow-only mechanism that also
  excludes tools a server adds later, so a **profile** `allow` list for a server stops `session
  start` and `session reconnect` with an error naming the server, and a server's own `allow` list
  is reported `context.tool_filter_unsupported` and not applied. Native deferral (`alwaysLoad`) is
  not emitted: [ADR 0016](../adr/0016-context-selection-through-native-harness-mechanisms.md) records its support as unknown.
- **Codex**: `tools.allow` and `tools.deny` become `enabled_tools` and `disabled_tools` on the
  server's table in the view's `.codex/config.toml`. Codex loads project config only from a trusted
  project: in an untrusted hall the existing `codex.hall_untrusted` doctor error stands and the
  filter is reported `context.tool_filter_not_applied`.
- **Other harnesses** (T3, OpenCode, OMP) are reported `context.tool_filter_unsupported`.
- `ivar context inspect --live-mcp` lists, per server, the tools with the heaviest schemas and
  their bytes, as a suggestion. Nothing is hidden by default: you accept by adding the tools to
  `tools.deny` in `ivar.json`.

A filter grants nothing: the guard still decides what a session may run. Only the effect of Claude
Code's `permissions.deny` is measured (2.1.358); the rest is not runtime-verified against the
harnesses (`ivar doctor` reports them `partial`).

### Profiles become native agents

Every profile of the hall (`ivar.json` and `.ivar/local.json`) except the implicit `all` is written
into a session's view dir as the agent `ivar-<profile>` before the harness launches, so a subagent
can run with a narrower context than the session:

- **Claude Code**: `.claude/agents/ivar-<profile>.md`, with the profile's denied MCP tools as
  `disallowedTools`. **Codex**: `.codex/agents/ivar-<profile>.toml`, with `enabled_tools` /
  `disabled_tools` per server and the hidden hall skills disabled. Codex needs a trusted project:
  in an untrusted hall no agent is written (`context.agent_not_applied`).
- An agent has the **intersection** of its profile and the session's: it only narrows, never widens.
  The hall's `ivar:policy` blocks are in every agent.
- What a format cannot express is reported per agent as `context.agent_partial`, and `ivar doctor`
  shows the capability as `partial`: a server `allow` list and skills under Claude Code, and
  instruction sources and ivar's tool groups under both.
- ivar writes only `ivar-*` files that carry its `ivar:generated` marker, and removes them when the
  profile is gone. Your own agents are never touched; one of yours named `ivar-*` is kept and
  reported `context.agent_conflict`.
- OpenCode, OMP and T3 are `unsupported`: no agent is written (`context.agent_unsupported`), and
  nothing is isolated.

Hidden is not blocked: the guard still decides what an agent may run. These definitions are not
runtime-verified against the harnesses. Choosing which agent a task uses is not part of this release.

### Hall root instruction files carry policy only

A session runs under the hall root, and Claude Code and Codex load the root `CLAUDE.md` / `AGENTS.md`
of every parent directory, so a profile could not filter anything those files held. `ivar sync`
now handles this by what `HALL.md` contains:

- **With an `ivar:policy` block**, the root `CLAUDE.md` and `AGENTS.md` become generated files
  instead of symlinks to `HALL.md`. They are marked `ivar:generated`, derive from `HALL.md`, and
  hold only the policy blocks plus one line saying the rest of the hall instructions is delivered
  inside an ivar session and lives in `HALL.md`. The session's own `CLAUDE.md` / `AGENTS.md` carries
  the rest, filtered by the profile, with the `on_demand` stubs, and never repeats the policy.
- **Without one**, nothing changes: all of `HALL.md` is policy, the root files stay symlinks, and
  the session adds nothing of `HALL.md`. `ivar doctor` notes that instruction filtering is
  unavailable for the hall (`instructions.filtering_unavailable`); add an `ivar:policy` block to
  turn it on.
  A hall with no block also gets a one-time `info` hint from `ivar doctor` or `ivar status` (not in
  `--json`); see [Policy and instructions](policy-block.md). Nothing is rewritten.

The session warning `context.deferral_unavailable` is now `context.profile_unavailable` (a profile
that does not resolve, so nothing was filtered or deferred). A hall without a policy block now
raises `context.profile_inactive` at session start when the profile defers or excludes anything,
because the root file loads the whole hall. Update anything that matches on the old code.

An agent opened at the hall root, outside a session, therefore gets the policy and the pointer line
but not the rest of the hall instructions. The change migrates on the next `ivar sync`, rewrites
nothing once current, and is reversible: remove the policy block and `ivar sync` restores the
symlinks. A root file you wrote yourself (no `ivar:generated` line) is never replaced. The hall's
guard wiring is untouched.

### `ivar.json` v6 → v7: skills at the hall root, opt-in

v7 adds `skills.expose_at_root`. A hall that does not set it behaves as on v6, and `ivar migrate` only
moves the version. Set it to `true` and an agent opened at the hall root without a session gets the
enabled hall skills through links in `.claude/skills` and `.agents/skills` (see
[Exposing skills at the hall root](skills.md#exposing-skills-at-the-hall-root)). The links are local to
each clone and never committed, and a profile's `skills` filter does not hide them. A binary that only
knows v6 refuses a v7 file; `ivar migrate --rollback` writes v6 back and refuses while `skills` is in use.

### Hall skills reach a session, not the hall root

A harness reads the skill dirs of the hall root, and a session runs below it, so a profile could not
remove a skill linked there. `ivar sync` and `ivar skill sync` now **remove** the root links ivar
created for hall skills (`.claude/skills/<id>`, `.agents/skills/<id>`, ...) and drop their records in
`.ivar/skills/state.json` and `.ivar/skills-local/state.json`; a session links the hall skills its
profile allows (`skills` in the profile) into its own view dir, before the harness launches. Anything
ivar did not create stays, and a second run changes nothing. The shipped `ivar-*` skills stay at the
root.

- The first session after a clone has its skills with no sync.
- An agent opened at the hall root, outside a session, gets no hall skills unless
  `skills.expose_at_root` is on (v7). Skill commands
  (`create`, `add`, `remove`, `enable`, `disable`, `sync`) refresh the open sessions' view dirs;
  `ivar skill doctor` reports a hand-made root link as `skill.root_link_unmanaged`.
- `ivar skill status` lists no root target, and `ivar skill doctor` reports a link left at the root as
  `skill.root_link_stale` (fix: `ivar skill sync`). `skill.target_missing`, `skill.wrong_link`,
  `skill.not_a_symlink`, `skill.broken_symlink`, `skill.target_orphaned` and `skill.orphaned_state`
  are no longer emitted. `ivar context inspect` reports skill filtering per provider as `partial`:
  user-level and plugin skills are external and never filtered.
- Hiding a skill is visibility, not permission; the guard stays the enforcement point, and its wiring
  is untouched.

## `ivar doctor` exits 1 on an error

`ivar doctor` used to exit 0 whatever it found. It now gives every finding a severity and exits:

* 1 when it finds an `error`;
* 0 when it finds only `warning` or `info` findings;
* 1 on a `warning` too, with the new `--strict` flag.

A script or hook that ran `ivar doctor` and relied on exit 0 now stops on a hall with an error
finding. Add `|| true` to keep the old behaviour, or read `--json`. The severity of each code is
in [doctor findings](../reference/doctor-findings.md).

`ivar doctor` also reports `context.*` findings and records each run in `memory.db`, where
`--since <run|date|last>` compares it with an earlier one. `--strict --since last` fails only on
new warnings. A hall that sets nothing keeps working; its `info` findings never change the exit
code. See [context findings](../reference/doctor-findings.md#context-findings-suppressions-and-history).

`ivar doctor --json` changes shape (schema `ivar.doctor/1`):

* each finding has `message` where it had `what`, `fix.action` where it had `fix`, and new
  `severity`, `subject`, `evidence` and `suppressible` fields;
* a `summary` counts findings by severity.

`ivar skill doctor --json` problems and the `ivar memory lint` issues (also the `memory_lint` MCP
tool) use the same finding shape. In `ivar skill doctor`, `message` replaces `what` and `fix`
replaces `fix_action`. The stable `skill.sync` action id and the safe/unsafe flag are gone: a
finding carries only the text and command of its fix, so a consumer can no longer tell which fixes
are safe to run automatically. In `ivar memory lint`, `subject` replaces `path`.

## The promise

> There will never be a hall you cannot open.

Narrower than it sounds, and worth reading precisely: every version that changes
the format ships the migration for it, and **the chain is never pruned** — so a
hall written by any past version still opens with any later one.

The one case `ivar` refuses is a hall written by a **newer** binary than yours. It
names both versions and does not touch the file. A half-understood state file is
worse than none.

## Local state: nothing to do

Session `state.json` files, lockfiles and per-feature state migrate on read and save the
migrated form without telling you. Nobody reviews these files, nobody shares
them, and deleting them costs a re-clone rather than work — so there is nothing
useful to say about it.

## `ivar.json`: you decide

It is committed. If upgrading `ivar` quietly rewrote it, that rewrite lands in
your next commit — and a teammate still on the older binary would then refuse
your commit as a version they do not understand. **One person's upgrade would
break someone else's checkout.**

So it is a team event, and it waits:

```sh
ivar migrate
```

It shows what would change and asks. Answer `y` and it advances the version,
then tells you to commit the result.

Three things worth knowing:

- **It asks, and it will not act if nobody is there to answer.** Piped or in CI,
  it prints what it would do and changes nothing. There is no `--yes`. A schema
  bump on a committed file should not be reachable by an unattended script.
- **Commit it promptly.** Between the migration and the commit, your hall is at a
  version your teammates' binaries may not accept.
- **Coordinate the upgrade.** Everyone should be on the new `ivar` before the
  migrated `ivar.json` lands on `main`.

## When someone else migrated first

You pull the hall and every command refuses:

```
blocked: ivar.json is at schema version 2, but this build of ivar only
         understands up to version 1
```

Run `ivar upgrade`. That is the whole fix — `ivar migrate` cannot help here, and
running it will tell you so rather than pretending:

```
ivar.json is at version 2; this build understands up to 1.
warning: schema version 2, but this build understands up to 1 — run `ivar upgrade`;
         this command cannot help
```

That run exits `1`, not `0`: the command worked, but your hall is unusable as it
stands.

## Checking without changing anything

```sh
ivar migrate --json     # reports the plan; still writes nothing unattended
ivar doctor             # everything else that might be wrong
```

`ivar migrate`'s `plan` field is one of `current`, `available`, `unreachable`, or
`too_new` — safe to poll from a script, since an unattended run cannot act.

## "Reports version 0"

```
ivar.json reports version 0, and this build has no migration to reach version 1.
```

Version 0 means **no `version` field at all**, and `ivar.json`'s first public
version is 1 — so there is no v0 to migrate from. This is almost always a file
that is not an `ivar.json`: a different tool's config, or a hand-written stub.
`ivar` refuses to relabel it as current, because adopting a foreign file as its
own is the one thing the format contract forbids outright.

See [On-disk format](../reference/on-disk-format.md) for the full contract.

## `mcp[].auth` needs no migration

`ivar` records `"auth": "oauth"` on a server whose OAuth client is kept on this machine only
(a client issued with a secret), so the proxy, `ivar mcp status` and `ivar doctor` know it
needs a login. A server with a public client gets an `oauth` block instead. The field is
optional and the manifest version does not change. A server with neither keeps reporting
`not-required` until you run `ivar mcp auth <server>` again. An older `ivar` rejects a file carrying `auth`, so
upgrade teammates before committing it.

## One MCP login for every provider

`ivar` keeps one OAuth login per MCP server in the hall, and every provider
reaches every server, stdio included, through `ivar mcp proxy <server>`. The
`ivar.json` version does not change. In a hall created before this, on each
machine, ask your agent: "move this hall to the single MCP login". The agent runs `ivar sync`, which rewrites
every server's entry to the proxy and warns about each server that needs a login
and has no stored token, and so exits `1`. The agent then runs
`ivar mcp auth <server>` once for each of those servers, and you approve each
login in the browser.

Tokens your harnesses stored are left untouched and unused. Until its login,
such a server answers each call with an error naming `ivar mcp auth <server>`, even where the harness still holds a valid token.
Restart running sessions so they load the new entry. A server `ivar` finds no
client for (its OAuth metadata cannot be reached or read, or it offers no client
registration) fails with `mcp.no_client` and `ivar mcp auth` reports why.
Slack is logged in with its partner client for Claude Code.

## Confidential MCP clients move out of `ivar.json`

A client issued with a secret now belongs to one machine and lives in
`.ivar/secrets/mcp-clients/<server>.json`, outside git; `ivar.json` keeps only
public clients as `oauth` blocks. Nothing to do by hand: on a machine that holds
the secret of an `oauth` block that names a `client_secret_env` (in the
environment or `.ivar/secrets/mcp.env`), the next `ivar sync` or
`ivar mcp auth <server>` moves the client to `mcp-clients/`, drops the block,
records `"auth": "oauth"` and deletes the `mcp.env` line. On a machine without
the secret, `ivar mcp auth <server>` registers a client of its own instead of
failing. Commit the changed `ivar.json` once.

## MCP transport rename is a content edit, not a migration

Upgrading `ivar` also introduces a **breaking change** to the `mcp[].type`
vocabulary. The only accepted values are now `http` and `local`; the previous
spellings (`stdio`, `sse`, `streamable-http`, and the OpenCode-native `remote`)
are rejected at parse time with a diagnostic that names the canonical
replacement.

`ivar migrate` does **not** rewrite these. Migration advances the file's schema
*version*; it does not edit the *content* of a committed field. The transport
rename is a hand-edit:

| Obsolete in `ivar.json` | Canonical |
|---|---|
| `"type": "stdio"` | `"type": "local"` |
| `"type": "sse"` | `"type": "http"` |
| `"type": "streamable-http"` | `"type": "http"` |
| `"type": "remote"` | `"type": "http"` (was never a valid Ivar value) |

After editing, re-run `ivar sync` to regenerate each provider's config file.
Claude Code and OMP receive `stdio`, OpenCode receives `local` and Codex receives no `type` key for a `local`
entry; both receive their remote spelling for an `http` entry. The full
translation table and the editor-discoverable schema are in
[On-disk format](../reference/on-disk-format.md).
