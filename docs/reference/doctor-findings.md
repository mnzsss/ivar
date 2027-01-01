# `ivar doctor`: findings, severities and exit codes

`ivar doctor` reports every problem as one `Finding`. `ivar skill doctor`, `ivar memory lint`
and `ivar plan lint` use the same type. It needs no network unless you pass `--github`.

## Exit codes

| situation | exit code |
| --- | --- |
| no findings, or only `warning` and `info` findings | 0 |
| any `error` finding | 1 |
| any `warning` finding, with `--strict` | 1 |

`info` never changes the exit code. The JSON keeps every finding whatever the exit code; only the
exit code depends on severity. A hall that cannot be found at all exits 2, as for any command.

## Severities

* `error`: something is broken. Every code not listed below is an `error`, and so is every code
  added later until it is given another severity.
* `warning`: advisory; nothing is broken yet.
  * Legacy layouts and names: `hall.working_docs_legacy_location`, `memory.legacy_docs`,
    `memory.legacy_hall_index`, `mcp.legacy_name`, `provider.legacy_command_modified`.
  * Stale state that a sync or a later run fixes: `provider.skill_stale`, `provider.command_stale`,
    `mcp.provider_config_stale`, `instructions.managed_block_stale`, `integrate.staging_stale`,
    `graph.repo_stale`, `graph.repo_incomplete`, `graph.watch_catchup_pending`.
  * `repo.undeclared_clone`: a local clone is absent from `ivar.json`. Doctor reports local
    blockers. Run `ivar sync` to remove it if safe or `ivar cleanup` to review it interactively.
  * Agents: `agent.unsupported_platform` (agent files on a system that cannot run them) and
    `agent.docker_rootful`.
  * `skill.root_link_unmanaged` (a hand-made hall-root skill link) and `skill.root_link_missing` (with
    `skills.expose_at_root` on, an enabled skill whose root link is gone; fixed by `ivar skill sync`).
  * `skill.root_copy_outdated`: the hall root holds a copy an older ivar made of a GitHub skill, and it
    differs from the skill. ivar cannot tell an old copy from an edited one, so it leaves it there.
  * Global findings, shown only by `ivar skill doctor`, not `ivar doctor`. Those `ivar skill sync -g` resolves: `skill.global.unpinned` (no exact version is recorded), `skill.global.not_downloaded` (the pinned content is absent here), and `skill.global.link_stale` (an agent link differs from the requested one). Choices for you: `skill.global.changed` (downloaded content was edited here), `skill.global.name_taken` (an agent already has a skill with that name), `skill.global.nested_repository` (a shared skill holds a git repository, so the next sync would refuse), `skill.global.repository_busy` (the global repository has a merge or rebase to finish, or no branch checked out, so the next sync would refuse), and `skill.duplicate_name` (same name appears in hall and global skills). Instructions: `skill.global.instructions_taken`, `skill.global.instructions_profile`, `skill.global.instructions_hidden` (Codex reads `AGENTS.override.md` instead of the linked file), and errors `skill.global.instructions_unsafe`, `skill.global.instructions_failed`, `skill.global.instructions_unchecked` (the instructions or the active profile could not be read, so the links were left as they are).
  * `skill.global.unreadable`: the global skills could not be read, and the hall's `ivar doctor` goes
    on without them. `ivar skill doctor` also gives it when it cannot check what would stop the next sync.
  * User edits ivar will not overwrite: `provider.skill_modified`, `provider.command_modified`.
  * Pending work: `hall.sync_unpushed`, `hall.sync_in_progress`, `memory.page_uncommitted`,
    `memory.retention_overdue`.
  * `codex.trust_unverified`: ivar could not read the Codex configuration to check trust.
  * `codex.guard_untrusted`: the Codex home trusts the hall but not its guard hook, so a Codex
    started outside ivar with that home (a T3 Code child) runs unguarded. ivar checks
    `$CODEX_HOME`, or `~/.codex`; for a T3 Code provider instance with its own home, run
    `CODEX_HOME=<that home> ivar doctor`.
  * Context: `context.duplicate`, `context.data_imperative`, `context.budget`,
    `context.generated_drift`, `context.suppression_unused`, and `context.size` when a file is within 20% of the limit its
    provider declares. A budget is advisory and never cuts anything.
* `error`: `context.capture_proxy_down`: `.claude/settings.local.json` points Claude Code at the hall
  capture proxy and the proxy is not running, so every Claude Code request in the hall fails.
  `ivar context capture off` removes the value.
* `info`: `memory.db_not_checked`, `context.near_duplicate`, `context.scope_overlap`,
  `context.measurement_gap`, `context.pricing_stale`, `context.gateway_missing`, `context.unused`,
  `skill.repo_prefixed`.

`memory.fts_corrupt` and `memory.db_corrupt` are both `error`s. The first means every `quick_check`
row of `memory.db` names a damaged FTS5 index of the schema, and `ivar memory repair` rebuilds it
without deleting anything. The second requires corruption, an incompatible `application_id`, or other integrity damage
confirmed on a fresh read-only connection with normal SQLite locking. Its fix, `ivar memory clean`,
deletes every observation. If verification cannot be completed, `memory.db_not_checked` reports
the reason and advises a retry.

`context.size` is an `error` when a file exceeds the limit its provider declares (the harness
truncates it). `context.reference_broken` and `context.symlink_outside` are `error`s, and so are
`context.budget_invalid` and `context.suppression_invalid`, which report a bad `ivar.json` entry.

`ivar skill doctor` problems are `error`, except the warning codes listed above
and `skill.repo_prefixed` (`info`: the repo skill is already available as
`<repo>--<name>`). Global errors include `skill.global.unsafe_link` (a link
leaves its skill, so no agent receives it), `skill.global.folder_failed`
(an agent folder could not be read or written) and
`skill.global.download_unreadable` (what was downloaded for a skill in use
cannot be read, so agent links stay as they are). `skill.unreadable` also applies
to a hall skill and is shown by `ivar doctor`. `ivar skill doctor` exits 0 for
any problem. `ivar plan lint` findings are `error`. `ivar memory lint` issues
keep the severity they had: `error` for page rules, `warning` for a broken anchor or a failed
reindex.

## Human output

Each finding starts with its severity, then the code and the text, then the fix:

```text
Problems in /home/me/hall:
  - [error] repo.bare_missing — `api` has not been cloned
    fix: Run `ivar sync` to clone it.
```

## `--json`

```json
{
  "ok": true,
  "schema": "ivar.doctor/1",
  "root": "/home/me/hall",
  "findings": [
    {
      "code": "repo.bare_missing",
      "severity": "error",
      "subject": "api",
      "message": "`api` has not been cloned",
      "evidence": null,
      "fix": { "action": "Run `ivar sync` to clone it." },
      "suppressible": false
    }
  ],
  "summary": { "error": 1, "warning": 0, "info": 0 }
}
```

`graph_watch_leader` and `removed` stay next to `findings` when they apply.

| field | meaning |
| --- | --- |
| `code` | a stable code, e.g. `repo.bare_missing` |
| `severity` | `error`, `warning` or `info` |
| `subject` | what it is about: a source id, a path or a name |
| `message` | the human text. Existing findings keep their text as it was |
| `evidence` | numbers and ids only, never file content; `null` when the check has none |
| `evidence.method` | `exact` (counted), `estimate` (derived) or `unknown` (not measurable) |
| `fix` | the fix; left out when a finding has no action, as in `memory lint` and `plan lint` |
| `fix.action` | the action to take |
| `fix.command` | the command that carries it out or verifies it, when there is one |
| `suppressible` | whether the finding can be silenced |

A consumer tells an error from a warning by `severity`, and an exact number from an estimate or an
unknown by `evidence.method`.

## Context findings, suppressions and history

The `context.*` codes come from the deterministic checks of `ivar context inspect`: sizes, hashes,
references and config, never meaning. Each carries `evidence` (numbers and ids, never content), a
message that states the impact, and a `fix` with a verify command where there is one. `subject` is
the origin, such as a source id or a file.

| code | what it says |
| --- | --- |
| `context.size` | a file against the instruction limit its provider declares (Codex: `project_doc_max_bytes`, 32 KiB) |
| `context.capture_proxy_down` | the hall `.claude/settings.local.json` points `env.ANTHROPIC_BASE_URL` at the capture proxy recorded in `.ivar/context/capture-proxy.json`, and that process is not running. An `error`: run `ivar context capture off`, or `on` to start it again |
| `context.measurement_gap` | ivar cannot measure something: a provider that declares no limit, or a file above the hall a harness may or may not load. It never invents a limit |
| `context.duplicate` | the same content, or copies of one source, in several places, across repos too. Only byte-identical content matches. One file that several repos import or link is left out. Instruction files containing only imports and blank lines are excluded from comparison |
| `context.near_duplicate` | instruction files or skills that one harness loads and that are at least 80% the same without being identical: the distinct lines both have, over all the distinct lines of the two. Lines are trimmed and blank ones ignored. `HALL.md` and every link to it are one file, which is never compared with itself. Files with fewer than 10 distinct lines are left out, like `policy`, plugin files and what ivar generates. Matching pairs that have a file in common are one finding: each file in it is at least `shared_percent` the same as another, but two of them may be less alike than that |
| `context.scope_overlap` | two instruction files in one scope that load together. A file that only imports another (an import-only `CLAUDE.md`) is left out |
| `context.reference_broken` | an `@import` of a missing file, or a broken memory link or citation (read from `ivar memory lint`) |
| `context.symlink_outside` | a link resolving outside the hall, its repos and the home directory. A user file may also link into `/nix/store` (where home-manager links from); a hall or repo file may not. Not suppressible |
| `context.data_imperative` | a `data` source with lines written as commands |
| `context.budget` | the initial context above its budget. Advisory |
| `context.unused` | a hall MCP server or a skill the inventory lists that no `session.tool` observation used, once at least 10 sessions have been observed in the retention window (30 days). Usage is inferred from the recorded tool calls: a body naming the server's tool prefix (`mcp__<hall>-<server>__`, or its Codex spelling with `_`), the skill's name in a `Skill` call, its `/<name>/SKILL.md` path, or a call to a tool the skill declares counts as use. A skill declares tools in a `uses` front matter key: exact `mcp__<server>__<tool>` names or `mcp__<server>__*` patterns; any other pattern is ignored. A skill that a `SessionStart` hook names is never reported: ivar reads the hooks of enabled plugins (`hooks/hooks.json` or the manifest's `hooks`) and of the hall's and the user's `.claude/settings.json` and `settings.local.json`, and links a hook to a skill whose directory its command, or a script it runs inside the plugin, the hall or the home, names. A script that builds the path at run time is not seen: suppress the finding. ivar never runs a hook |
| `context.generated_drift` | the generated-file checks above (`instructions.*`, `provider.*_stale`, `provider.*_modified`, `mcp.provider_config_stale`) found drift. It summarises their findings; it does not look again |
| `context.conflict` | semantic, `--semantic` only: two sources that may contradict each other. Unresolved until you decide; ivar changes nothing |
| `context.scope_too_broad` | semantic, `--semantic` only: a rule that may apply more widely than it should |
| `context.stale_semantic` | semantic, `--semantic` only: a decision that a later source may supersede. The page stays as history |
| `context.pricing_stale` | the price table is over 90 days old |
| `context.suppression_invalid` | a `context.suppressions` entry that cannot apply. Not suppressible |
| `context.suppression_unused` | a valid `context.suppressions` entry that matched no finding. Not suppressible |

### Semantic findings (`--semantic`)

`ivar doctor --semantic` is opt-in and never part of a plain `ivar doctor`. It is your consent to
send the hall's canonical sources to the agent you configured, through `ivar agent run` with the
[`ivar-audit-context-rules` skill](../guides/context-optimize.md#semantic-findings). Those are instruction
files, skills, and `decision`, `gotcha` and `procedure` memory pages of the hall, with the
`ivar:policy` regions as read-only input. Derived artifacts, the user's home and files outside the
hall and its repos are not sent.

* They are **hypotheses**. Human output prefixes them with `hypothesis:` and ends them with
  `(confidence: low|medium|high)`; `--json` adds `confidence` to the finding, which no other
  finding has. They are never above `warning`, so only `--strict` makes them exit 1, by the same
  `--since` rules as any warning.
* `conflict` and `stale_semantic` name two sources ivar could resolve, or they are dropped.
  `conflict` is unresolved: nothing picks a winner or edits a file. `stale_semantic` never edits or
  deletes a decision page.
* A finding that cites a policy region cannot be suppressed; the others can, like
  `context.duplicate`.
* The proposals the agent returns are saved in the format of
  [`ivar context optimize`](../guides/context-optimize.md) with `layer: "semantic"`, and applied
  only with `ivar context optimize --apply <id>`.
* One run sends as many sources as one prompt holds, those not yet analysed at their current text
  first, and says how many remain; run again to cover them. A conflict between sources of different
  runs can be missed. A new version of the `ivar-audit-context-rules` skill starts over.
* The room left goes to sources already analysed, those sent longest ago first. Once all are
  covered, ivar sends each source again within as many runs as the hall has candidate sources, and
  each piece of a long one within that number times its pieces. The bound counts runs that reach the
  agent with room left after what changed: under 30,000 bytes of changes, any source still fits.
* Policy regions always have room in the prompt, however many sources wait; a very long one is cut.
* A source longer than half a prompt is read piece by piece, a piece a run, so others share the
  prompt with it, and counts as covered only once all of it was sent; an edit to it starts it over.
  A later run with room for it reads the next piece, ahead of other analysed sources but the one
  sent longest ago, and what the agent raised on a piece stays until a run sends that piece again
  and the agent does not repeat it. The run says how many are read only in
  part. `--json` has `semantic.covered`, `semantic.total` and `semantic.clipped` (absent when zero).
* The short sources beside a piece take turns: each send of that piece starts, in id order, after
  the last one it took. Within as many sends of a piece as the hall has short sources, every source
  that fits beside it has gone with it, counting sends with room for the next in turn. A source too
  long for that room (about 35,000 bytes beside a full piece) does not go with it, and two long
  sources seldom share a prompt, so a conflict with either can be missed.
* A proposal that names no source that was sent is dropped and counted with the failed checks.
* When the proposals or the cache cannot be written, the findings are still reported, coverage stays
  what was saved before and the run says why (`semantic.reason`, with `state` still `ran`).
* The answer is cached in `.ivar/context/semantic-cache.json` by the hashes of the sources, so once
  everything is covered and unchanged nothing is sent; `--json` says `"state": "cached"` under
  `semantic`.
* With no agent tool, a timeout, an agent failure or an invalid response, doctor prints
  `semantic analysis unavailable: <reason>`. That is not a clean result, and the exit code does not
  change. In `--since`, the semantic codes of an earlier run are `not_evaluable` then.

### Budget

`context.budget` in `ivar.json` is optional:

```json
{ "context": { "budget": { "window_tokens": 200000, "initial_percent": 15, "classes": { "skill": 3000 } } } }
```

Without a budget, `context.budget` is raised when the initial context (the largest token count,
skill bodies left out) is above 15% of the model's window. The window is `window_tokens`, else the
one the harness last reported; an unknown window raises nothing. A class budget applies only when
declared, and `policy` can never be budgeted. An invalid budget is a `context.budget_invalid`
finding and is ignored.

### Suppressions

`context.suppressions` in `ivar.json` silences findings the hall cannot fix, such as text in a
plugin cache that the next update overwrites:

```json
{ "context": { "suppressions": [
  { "code": "context.data_imperative", "scope": "external:<plugin-cache>/*", "reason": "third-party plugins, rewritten on update" },
  { "code": "context.duplicate", "scope": "skill:shared", "reason": "kept for two harnesses" }
] } }
```

| field | required | what it holds |
| --- | --- | --- |
| `code` | yes | a suppressible code (below) |
| `scope` | yes | the finding's `subject`, exactly as `ivar doctor --json` prints it, or a prefix ending in `*` |
| `reason` | yes | why the finding is silenced; listed beside it in `suppressed` |

`scope` matches the finding's `subject`. Without `*`, it must equal the subject. A trailing `*`
makes it a prefix: it matches any text, `/` included, so `external:<plugin-cache>/*` covers every
file below that directory. `**` at the end means the same as `*`. ivar refuses a `*` anywhere else.
A plain prefix with no `*` (`external:<plugin-cache>/`) matches only a subject equal to it.

Suppressible codes: `context.size`, `context.duplicate`, `context.near_duplicate`,
`context.scope_overlap`,
`context.data_imperative`, `context.budget`, `context.measurement_gap`, `context.pricing_stale`,
`context.generated_drift`, `context.reference_broken`, `context.unused`, and the semantic
`context.conflict`,
`context.scope_too_broad` and `context.stale_semantic`. `--json` marks these findings
`"suppressible": true`. `context.symlink_outside`, `context.budget_invalid`,
`context.suppression_invalid`, `context.suppression_unused`, any other code, and any finding on a
`policy` source can never be silenced.

An entry missing a field, naming a code that cannot be suppressed, or with a misplaced `*` is a
`context.suppression_invalid` error and silences nothing. A valid entry that matched no finding in
the run is a `context.suppression_unused` warning, so a mistyped `scope` does not fail silently.
`--json` lists what was silenced in `suppressed`, with its scope and reason.

### History and `--since`

Every `ivar doctor` run is recorded in `memory.db` (`findings_runs`, `findings_history`) with its
time, the hash of `ivar.json` and the ivar version, and kept 90 days. A finding is identified by
its code, subject and a short hash of its evidence. `--since <run|date|last>` sorts findings into:

* `resolved`: in the baseline, and its check ran again without finding it;
* `persistent`: in both;
* `new`: only in this run;
* `not_evaluable`: in the baseline, and its check did not run this time (for example no provider
  supports context). It is never reported as resolved.

A date names the last run on or before that day. With no matching run, nothing can be told apart
and `since.baseline` is `null`. `--strict --since last` fails on an error, and on a warning only
if it is new. The history is recorded only in a `memory.db` this ivar already owns; doctor does
not migrate or clean one for it.
