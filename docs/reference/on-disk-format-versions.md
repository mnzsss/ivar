# On-disk format: current versions

Part of the [on-disk format](on-disk-format.md) contract: the version each file
carries today and what changed at each version.

## Current versions

| file | version |
| --- | --- |
| `ivar.json` | 8 |
| `.ivar/features/<feature>/feature.json` | 3 |
| `.ivar/features/<feature>/execution/run.json` | 3 |
| `.ivar/features/<feature>/remote.json` | 1 |
| `<view dir>/state.json` | 1 |
| `.ivar/agents/runs/<agent>/<run-id>.json` | 1 |
| cleanup record | 2 |
| `~/.ivar/global/settings/config.json` | 1 |

`<view dir>/state.json` is a session's record, one per View Dir
(`.ivar/sessions/<id>/` or `.ivar/features/<feature>/sessions/<id>/`). The hall
itself has no state file of its own. The cleanup record is the file
`ivar feature cleanup <feature> --record <path>` takes. Schema 1 records,
which carry `approvals.documentation`, are still accepted. A test fails the
build when this table and the version constants in the code disagree.
`remote.json` is a feature's local record of what this machine last pushed
or pulled ([on-disk format](on-disk-format.md), "Feature snapshots"); it never
enters the snapshot.

`ivar.json` starts at 1. There is no version 0 to migrate from: a file with no
`version` field is not an `ivar.json`, and is rejected rather than adopted. A
migration chain may begin at its format's earliest supported version — `ivar.json`'s
chain is `[1→2, 2→3, 3→4, 4→5, 5→6, 6→7, 7→8]` — and v0 stays unreachable.

### `run.json` v3

v3 adds the optional `t3_thread` to an entry of `coordinators`: the T3 Code thread that coordinator attached
from. It is absent when there was none, so the v2 → v3 step changes only `version`. An `ivar` that only knows
v2 rejects unknown fields in an entry, so the version is what makes it refuse with a message that says the
receipt is newer than the binary ([ADR-0022](../adr/0022-the-run-receipt-names-the-coordinating-t3-thread.md)).

```json
{ "session": "…", "provider": "t3", "attached_at": "2027-01-01T00:00:00Z", "t3_thread": "…" }
```

### `ivar.json` v8

v8 adds one optional setting, `workflow`: which provider and model each stage of a feature runs on. Nothing
is written for a hall that does not use it, so the v7 → v8 step changes only `version` and `$schema`, and a
v7 hall behaves exactly as it did, with every stage inheriting. A file at v8 is refused by an `ivar` that only
knows v7, which is why the step is explicit (`ivar migrate`) and reversible: `ivar migrate --rollback` writes v7
back, byte for byte, and refuses while the file has `workflow`. The shape, validation and precedence are in
[the `workflow` setting](on-disk-format-workflow.md).

### `ivar.json` v7

v7 adds one optional setting, `skills.expose_at_root`. Nothing is written for a hall that does not use
it, so the v6 → v7 step changes only `version` and `$schema`, and a v6 hall behaves exactly as it did:
the hall root holds no hall skill.

```json
{
  "version": 7,
  "skills": { "expose_at_root": true }
}
```

With it `true`, `ivar skill sync` (and the commands that change skills) link every enabled hall-wide
skill into the root skill dir of each configured provider that has one (`.claude/skills`,
`.agents/skills`), so a thread opened at the root without a session sees them. A profile's `skills`
filter does not hide them there. A file at v7 is refused by an `ivar` that only knows v6, which is why
the step is explicit (`ivar migrate`) and reversible: `ivar migrate --rollback` writes v6 back, byte
for byte, and refuses while the file has `skills`.

### `ivar.json` v6

v6 adds three optional settings. Nothing is written for a hall that uses none, so the
v5 → v6 step changes only `version` and `$schema`, and a v5 hall behaves exactly as it did:
the implicit `all` profile restricts nothing.

```json
{
  "version": 6,
  "context": {
    "default_profile": "lean",
    "profiles": {
      "lean": {
        "extends": "base",
        "skills": { "deny": ["big-skill"] },
        "sources": { "allow": ["AGENTS.md", "class:skill"] },
        "mcp": { "github": { "allow": ["search_issues"] } },
        "ivar_tools": ["graph", "memory"]
      }
    }
  },
  "mcp": [ { "name": "github", "type": "http", "url": "https://example.com/mcp", "tools": { "deny": ["delete_repo"] } } ]
}
```

`context.profiles` and `context.default_profile` declare [context profiles](../adr/0017-profile-precedence-and-the-local-overlay.md);
`mcp[].tools` is `{"allow": [...]}` or `{"deny": [...]}`. `context.budget`, `context.telemetry`
and `context.gateway` were already part of v5 and do not change. A file at v6 is refused by an
`ivar` that only knows v5, which is why the step is explicit (`ivar migrate`) and reversible:
`ivar migrate --rollback` writes v5 back, byte for byte, and refuses while the file uses a v6 setting.

`session start --profile` and `session reconnect --profile` record the chosen profile as an optional
`profile` field of a session's `state.json`. The field is absent for the implicit `all`, and the
file stays at version 1.

The optional `.ivar/local.json` (gitignored, not part of the migration chain) carries a user's own layer:

```json
{ "version": 1, "context": { "default_profile": "lean", "profiles": { "lean": { "skills": { "deny": ["x"] } } } } }
```

It also takes `context.capture` (`enabled`, default `false`; `codex_upstream`, `chatgpt` or `api`, default `chatgpt`), which turns on request capture for the user's sessions. An unknown key under `context.capture` is an error, and `ivar.json` has no capture setting. `session start --capture` records `capture_requested: true` in a session's `state.json` (absent otherwise, and still version 1) so that a later `ivar session sandbox` launch honours it; the upstream always comes from `local.json`.

### `ivar.json` v2

v2 adds two things, both with embedded defaults so v1 files migrate cleanly:

```json
{
  "version": 2,
  "integration": { "via": "local", "strategy": "squash" },
  "repos": [
    { "name": "api", "url": "git@github.com:acme/api.git",
      "default_branch": "main", "checks": ["cargo fmt --check", "cargo test"] }
  ]
}
```

`integration` is the hall's per-field default (CLI > feature > hall > embedded)
and `checks` are the repo's ordered verification commands. Migrating `ivar.json`
from v1 is explicit — `ivar migrate` — because the file is committed.

### `ivar.json` v3

v3 adds one optional field to an `mcp` entry: `oauth`, the OAuth client
`ivar mcp auth` logs in with: the client ID metadata document, a dynamic
registration, Figma's own, or one you declare by hand. An `http` entry that
carries it is proxied: every provider config runs `ivar mcp proxy <server>` in
place of the URL, and the hall holds the tokens.

```json
{
  "version": 3,
  "mcp": [
    {
      "name": "figma",
      "type": "http",
      "url": "https://mcp.figma.com/mcp",
      "oauth": { "client_id": "…", "client_secret_env": "IVAR_MCP_ACME_FIGMA_SECRET" }
    }
  ]
}
```

Since confidential clients moved to `.ivar/secrets/mcp-clients/`, `ivar` no longer writes
`client_secret_env`; a block that names one is moved off `ivar.json` by the next `ivar sync`
or `ivar mcp auth` on a machine holding the secret. `client_id` is not a secret. `client_secret_env` is the *name* of an
environment variable — never a value — the same reference convention `env`
already follows elsewhere in an `mcp` entry. It is optional: a public OAuth
client that was issued no secret omits `client_secret_env` entirely. The
`oauth` block is absent by default, so v2 → v3 adds nothing to a hall that
never used it; migrating is still explicit (`ivar migrate`) because the file
is committed.

The `name` stored here (`figma`, above) is canonical and unqualified. Providers
never see it directly: the key of each provider's MCP config (`.mcp.json`,
`opencode.json`, Codex's and omp's) is `<hall>-<server>`, derived from the hall
this manifest belongs to (`acme-figma`, in a hall named `acme`). No provider logs
in by itself: `ivar mcp auth`, the argument of `ivar mcp proxy`, the token file
and the client file in `.ivar/secrets/mcp-clients/` all take the canonical name.
This is a breaking change from previous behaviour, where the stored name was
used verbatim at every provider boundary. A hall whose entry is already
hall-qualified (`figma-acme`, say) must rename it to the canonical form by hand
and re-run `ivar sync` — `ivar` will not rewrite a committed, hand-edited file
by guessing at intent.

### `ivar.json` `mcp[].auth` key

`auth` is an optional field on an `http` `mcp` entry. Its only value is `"oauth"`: the
server is known to require OAuth. `ivar` writes it when the server's client is kept on this
machine only (a client issued with a secret, in `.ivar/secrets/mcp-clients/`), so the proxy,
`ivar mcp status` and `ivar doctor` treat the server as needing a login and report it as
`authenticated`, `expired` or `missing` instead of `not-required`.

It is separate from `oauth`. `oauth` is a public client `ivar` logs in with (`client_id`),
shared through `ivar.json`; `auth` carries no client and no secret. A server that carries
`oauth` is already treated as requiring auth.

```json
{ "name": "prisda", "type": "http", "url": "https://mcp.example.com/mcp", "auth": "oauth" }
```

It adds no `ivar.json` version, and `schema/5.json` gains the property in place, the way the
other additive `mcp` fields did. An `ivar` older than the field rejects the whole file as having
an unknown field, so a hall that records it needs every teammate on a release that knows it.
A hall written before the field existed keeps reporting such servers as `not-required` until
`ivar mcp auth` runs for them again; `status` makes no network call to find out sooner. A server
that needs no auth (a login that stored no credential) is never marked.

### MCP transport migration (v2 → v3 vocabulary change)

The MCP `type` field uses the canonical names `http` (a remote server reached
over HTTP) and `local` (a local process spawned via stdio). The previously
accepted spellings — `stdio`, `sse`, and `streamable-http` in the manifest, and
the OpenCode-native `remote` — are rejected at parse time with a diagnostic that
names the canonical replacement.

This is a **breaking change**. An existing committed `ivar.json` using any of
those spellings stops loading until you edit it by hand:

| Obsolete spelling in `ivar.json` | Canonical replacement |
|---|---|
| `"type": "stdio"` | `"type": "local"` |
| `"type": "sse"` | `"type": "http"` |
| `"type": "streamable-http"` | `"type": "http"` |

`ivar migrate` advances `ivar.json`'s *schema version* (for example v1 → v2 →
v3); it does **not** rewrite transport spellings. That rename is part of the
manifest's content, not its version chain, so it is a team event like the
version bump — one person upgrades, the team agrees, then you edit and commit.
See [Migration and provider translation](on-disk-format.md#migration-and-provider-translation)
for how each canonical value materialises at each provider boundary.

### `ivar.json` `memory` key

`memory` is an optional object with three optional fields:

- `capture`, on unless set to `false`;
- `handoff_ttl_days`, the days an open handoff or a pending message stays visible. It
  must be 1 or more, and defaults to 7;
- `accepted_update_numbers`, a list of `NNN-` numbers of `docs/memory/update/` whose
  collision `ivar memory lint` accepts (`lint.update_number_duplicate`). Empty when absent.

It adds no `ivar.json` version: a hall that never sets it stays at its current version,
keeps capturing and keeps the 7-day expiry.

```json
{ "memory": { "capture": false, "handoff_ttl_days": 3 } }
```

An `ivar` older than a field rejects the whole file as having an unknown field, so
a hall that sets it needs every teammate on a release that knows it. When every field
is back at its default and the list is empty, the key is removed.

### `ivar.json` `context` key

An optional object. `telemetry`, on unless set to `false`, stops
the [usage import](../guides/context-inspect.md#session-usage). `gateway`, off unless
set to `"omnirouter"`, opts into [the gateway source](../guides/context-inspect.md#gateway-usage);
`path` then overrides the default database, `~/.omniroute/storage.sqlite` (a leading `~/` is
the home directory). `budget` and `suppressions`
configure the [`context.*` findings](doctor-findings.md#context-findings-suppressions-and-history)
of `ivar doctor`. None adds an `ivar.json` version, and an `ivar` older than a key
rejects a file that sets it.

```json
{ "context": { "telemetry": false, "budget": { "initial_percent": 15 }, "suppressions": [] } }
{ "context": { "gateway": "omnirouter", "path": "~/.omniroute/storage.sqlite" } }
```

### `ivar.json` `auto_commit` and `auto_push` keys

Two optional booleans, both on unless set to `false`, switch off what `ivar` does to the
hall's git repository on its own (see `ivar hall sync`):

- `auto_commit: false` — operations `ivar` runs by itself neither commit what they wrote nor
  push. It also stops the push, since there is nothing new to send.
- `auto_push: false` — they commit, but do not push.

`ivar hall sync`, run by a person, ignores both. They add no `ivar.json` version, and an
`ivar` older than the keys rejects a file that sets them, so a hall that sets either needs
every teammate on a release that knows them. A key at its default is left out of the file.

```json
{ "auto_commit": true, "auto_push": false }
```

### `ivar.json` `auto_resolve` key

An optional boolean, on unless set to `false`. When `ivar hall sync` meets a rebase conflict that
its fixed rules do not cover, it runs the built-in `hall-sync-resolver` agent to settle it.
`auto_resolve: false` turns that agent off: the fixed rules still apply, and any other conflict
aborts the rebase and leaves the hall as it was. Unlike `auto_commit` and `auto_push`, it applies
to `ivar hall sync` run by a person too. It adds no `ivar.json` version, and an `ivar` older than
the key rejects a file that sets it. A key at its default is left out of the file.

```json
{ "auto_resolve": false }
```

### `ivar.json` `agents` key

An optional object of hall-wide scheduled-agent settings. Its one key today is
`problem_notify`, a string: an `http(s)://` URL or `telegram:<chat_id>`, the values an
agent's `notify` takes. The hall tells that target when an agent run ends `blocked`,
including when the provider check before a `runtime: host` run fails; see
[Hall problem notifier](../guides/scheduled-agents-recovery.md#hall-problem-notifier). A value that
is neither a URL nor a Telegram chat is refused when the file is read
(`manifest.invalid_problem_notify`), and an unknown key under `agents` is a parse error.
It adds no `ivar.json` version, and an `ivar` older than the key rejects a file that sets it.
The key is left out of the file while unset.

```json
{ "agents": { "problem_notify": "https://hooks.example.com/ivar" } }
```

The hall memory database has its own schema version, `memory_schema.version`, which is
15 today; see [Memory database](on-disk-format-databases.md#memory-database-ivarmemorydb).

The graph database has its own schema version, 12 today. Version 12: hall `docs/memory/` files
lose their content-index rows; see
[Graph schema v12](on-disk-format-databases.md#graph-schema-v12).

### `feature.json` v3

v3 adds the nested-subfeature fields. Only the child side of the lineage is
stored — `parent` — and children are derived by scanning:

```json
{
  "version": 3,
  "name": "checkout-tax",
  "branch": "checkout-tax",
  "parent": "checkout-v2",
  "base": "checkout-v2",
  "integration": { "via": "pr" },
  "promotions": {
    "api": {
      "worktree": "ready",
      "base": "checkout-v2",
      "integration_receipt": {
        "source_sha": "…", "target_branch": "checkout-v2", "result_sha": "…",
        "via": "pr", "strategy": "squash", "pr_url": "https://github.com/…/pull/7",
        "verification": {
          "command_fingerprint": "…",
          "child": [ { "command": "cargo test", "success": true, "exit_code": 0, "diagnostic": "" } ],
          "parent": [],
          "pr_checks": [ { "name": "ci", "bucket": "pass" } ],
          "verified_at": "2026-08-14T12:00:00Z"
        }
      }
    }
  }
}
```

`parent` and `integration` default to absent, and `integration_receipt` to null,
so v2 files migrate in place — local state migrates silently on read. No feature
stores a child list, and no lifecycle field is persisted: the integration state
is derived from the close record plus receipt freshness. Child branches and
worktrees are retained after integration so receipt validation stays exact.

A promotion also carries `delivered_sha`, the tip `ivar feature deliver` last
pushed that repo's branch at. It is optional and left out until a delivery
pushes, the same as `pr_url`, so it adds no `feature.json` version: a file
without it reads as before, and an `ivar` older than the field rejects a file
that has it.

```json
{ "promotions": { "api": { "worktree": "ready", "delivered_sha": "9fceb02d0ae598e95dc970b74767f19372d61af8" } } }
```

## Editor schema discovery

Every newly generated `ivar.json` begins with the `$schema` property pointing
at the document for the version it was written as:

```json
{
  "$schema": "https://ivar.run/schema/6.json",
  "version": 6,
  "graph": {
    "paths": ["brand"]
  },
  …
}
```

`graph.paths` lists hall-root directories that `ivar graph index --path <dir>` added.
Each later `ivar graph index` and the graph watcher keep them indexed;
`ivar graph clean --path <dir>` removes an entry. The key is absent when the
list is empty. `.ivar` is ivar's own state and cannot be listed, except
`.ivar/skills`, the hall's committed skills.

An editor that supports JSON Schema (VS Code, Cursor, Zed, OpenCode) uses that
reference to validate the file, offer completion for every field and enum value,
and flag a typo or a stale transport spelling before `ivar` ever sees the file.

Version 5 removed the `skills` key (`skills.targets`), which nothing read:
shipped skill targets follow `providers.available`. A v4 file loads unchanged, and
`ivar migrate` writes it as v5 without the key.

The URL carries the version because the document pins `version` with `const`.
One document could only describe one version, and an editor fetching it for any
other version would report an error on a file that is correct. `ivar` never
reads the value on disk: a write stamps the URL for the version it just wrote,
so a hall that predates the property, or carries the old unversioned URL, is
corrected by the next command that touches its manifest.

The same documents are checked in under `schema/`, packaged in the crate, and
attached to every GitHub release as `ivar.schema.<version>.json` — pinned to
that tag, where a branch is not. They are generated from the manifest types by
`cargo run --example generate-manifest-schema`, and a test fails the build when
the checked-in copy and the types disagree, so there is no second copy to
drift.

Documents begin at version 4, the first version whose schema was ever
published; `ivar.run/schema/1.json` through `3.json` answer 404 because no
such document exists.

**A published document is frozen.** Once a version's document has shipped in a
release, its bytes never change — halls on that version resolve their
`$schema` against the copy that shipped, and an edit would invalidate them
silently. A correction ships as a new manifest version, never as an edit to a
released document. Nothing enforces this mechanically; `git log -- schema/` is
the audit.
