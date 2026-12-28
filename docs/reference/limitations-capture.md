# Limitations of session capture

What session capture does not record, and what it costs. The page index, the memory
tools, handoffs and script approvals are in [Limitations of memory](limitations-memory.md).
See [Limitations and failure modes](limitations.md) for the rest of `ivar`.

Capture records four events per session into `.ivar/memory.db`: `session.started`,
`session.prompted`, `session.tool` and `session.ended`. It records an event only when
the provider's hook exposes it.

The guard appends a sanitized `guard.denied` event to the delivery spool for
denials associated with a session in a hall. The body includes the tool, requested
targets, reason and the check that denied it (`path`, `policy` or `shell`).
After a drain, the event appears in `memory_read_session_observations`.
Only the decision hook writes it, and spool errors leave the decision unchanged.

## Hook cost on every tool call

Each captured event is one `ivar memory capture` process. On Claude Code the hook
adds an entry beside the guard on every tool call. On Codex `.codex/hooks.json` runs one
`ivar memory capture` entry per event (`SessionStart`, `UserPromptSubmit`, `PostToolUse`,
`SessionEnd`). On OMP and OpenCode the plugin spawns one process per event. The process reads at most 8 MiB of the payload, cuts
the event body to 32 KiB before redaction and 4 KiB after, and only appends a line to a file under
`.ivar/spool/memory/`; it opens SQLite only to bind a finished subagent dispatch to its `agent:<feature>/<task>` task (current schema only, no migration, 250 ms lock wait). The marker must be the prompt's first word, with a space after the task: `agent:feat/t1,` is ignored without a diagnostic. A body that is a JSON object is cut
field by field instead. It stays a valid JSON object, cut strings end in `…`, and
the object gets `"truncated": true`. If the object cannot be made to fit, only
`tool`, `truncated` and `fields_dropped` remain. The whole body is parsed first. Measured on an optimised binary,
the hook's p95 was about 15.8 ms per event. A slow disk or a debug build costs more.

## Events a provider does not expose

| Provider | Gap |
| --- | --- |
| OpenCode | No session end, so no `session.ended` is recorded. Its `tool.execute.after` reports `failed: false`, so no OpenCode `session.tool` is recorded as a failure and none gets importance 6. |
| Codex | No `PostToolUseFailure` event, so every captured tool arrives with `failed: false`: no Codex `session.tool` is recorded as a failure and none gets importance 6. Its hooks run only after you trust the project and the hook in Codex (`$CODEX_HOME/config.toml`); until then nothing is captured and `ivar doctor` reports `codex.hall_untrusted` or `codex.guard_untrusted`. Measured against codex-cli 0.172.0. |
| T3 Code | `session.ended` is recorded when the thread is closed (archived) with reason `other`, not when a turn finishes, so an idle open thread has no end yet. Deleting a thread or quitting the app was not tested. T3 hosts Claude Code, so it uses the Claude Code hooks. |

The payload fixtures under `tests/cli/capture_payloads` are written by hand from each
provider's documented hook format. They were not recorded from live sessions, so a
provider that changes its payload shape is caught by `ivar doctor`
(`provider.capture_hook_missing`) only when the hook disappears, not when it changes.

## Events lost or delayed

- A session spool is capped at 8 MiB. Past the cap, events are counted in
  `<key>.dropped` and discarded. `ivar doctor` reports them as `memory.spool_dropped`
  until a drain acknowledges the count, and for 7 days after the last drop.
- Events reach `memory.db` only when a drain runs. `ivar memory status` drains on demand,
  and the `ivar graph mcp` leader drains while it runs. The leader does not drain when
  `GraphDb::open` fails, so with a broken graph database only `ivar memory status`
  drains.
- A hook that opened `<key>.jsonl` just before a drain renamed it can append to the
  renamed file after the drain read it. The window is microseconds and the event is
  lost. This is accepted.
- Sanitising redacts known secret patterns before an event reaches disk. A secret
  in a shape no pattern matches is stored as written.

## Retention

The leader of `ivar graph mcp` deletes `session.*` observations of sessions whose last
observation is older than 30 days, once at start and then every hour. A hall without a
running leader never sweeps, `ivar doctor` reports `memory.retention_overdue` after
37 days, and a broken graph database stops the loop. `delivery.*`, `handoff.*` and
`message.*` observations are kept; `ivar memory clean` deletes the whole database.

The same sweep deletes request fingerprints of prompts more than 90 days old. They outlive
the 30-day observations on purpose, so repetition can be seen over a longer window, but
only the 90 days. A fingerprint carries no version: when the normalization rules change,
the new rules apply to prompts captured from then on and to a migration's backfill of the
observations still retained (the last 30 days), and every older fingerprint keeps the form
it was written in. Until those age out, the same request can have two forms.

The sweep also maintains the automation decisions: it deletes a declined decision that no
fingerprint of the 90 days matches any more and a deferral the day after its `until`, and
never an accepted one.

`ivar automation scan` matches words, not meaning: two prompts that ask the same thing in
different words are two requests, and a request typed outside an `ivar` session counts for
no session. It sees only fingerprints already in `memory.db`, so with `--no-drain`, or when
the drain fails, the newest prompts are missing. A fingerprint written in the older form
(see above) can fail to join a newer one until it ages out.

The same sweep compacts `memory.db` once free pages are at least a quarter of the file
and at least 32 MiB. Until then the space of deleted rows stays in the file. The compaction
can need free disk space of up to twice the size of the file, partly in the temporary
directory; when it fails, nothing is reported and the next sweep tries again. While it runs,
other writes to `memory.db` wait, and those that give up are
[lost or fail](on-disk-format-context.md#compaction). There is no command to compact by hand.

The same sweep marks handoffs and messages past `memory.handoff_ttl_days` as expired, and
deletes accepted, popped, cancelled and expired rows 30 days after they ended. The read
tools skip an expired row on their own, so a late sweep only delays the deletion.

## Session pages

`ivar` writes one `session` page per provider conversation in
`.ivar/memory/session/<id>.md`, by template, with no model call. A conversation is
consolidated once it ends (`session.ended`) or after 30 minutes without observations,
and `ivar session stop` consolidates the conversations of that session right away.
The MCP leader consolidates every 5 seconds. `memory_query`, `ivar memory query`,
`memory_recent` and `memory_read_session_observations` consolidate before they read,
and skip the pass when another process holds `memory.lock`. The two query commands
also skip reindexing when the lock stays busy. `ivar memory status` and `ivar session stop`
wait for the lock.

- A conversation with no observation of importance 4 or more gets no page.
- OpenCode has no session end, so its pages appear after 30 idle minutes or on stop.
- A page expires 30 days after the conversation's last observation. The hourly sweep
  deletes it, so an expired page can still be returned for up to an hour.
- `pinned: true` keeps a page past 30 days; an explicit `expires_at` always applies.
  Only `memory_patch_page` sets them, and regeneration keeps both.
- The page is regenerated only when the conversation has new observations; hand edits
  to its body are lost on the next regeneration.
- A failed pass is recorded in `.ivar/spool/memory/_consolidate.json`. `ivar doctor`
  reports it as `memory.consolidate_failed` and `ivar memory status` prints it.

## The hall capture proxy

`ivar context capture on` covers every Claude Code session in the hall, including those
T3 Code launches. See [ADR-0019](../adr/0019-a-hall-capture-proxy-for-harnesses-ivar-does-not-launch.md).

- Its token is on disk, in `.ivar/context/capture-proxy.json` and `.claude/settings.local.json`,
  and any agent in the hall can read it.
- A proxy that dies fails every Claude Code request in the hall until `ivar context capture off`.
  `ivar doctor` reports it as `context.capture_proxy_down`.
- Which value Claude Code uses when the settings `env` and a launcher both set a base URL is not
  verified at runtime, so the T3 capability is `partial`.
- Claude Code only. Codex is not captured by the hall proxy, also not under T3.
- A capture without an upstream `request-id` matches no session.
