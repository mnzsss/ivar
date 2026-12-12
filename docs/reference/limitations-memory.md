# Limitations of session capture and memory

What session capture does not record, and what it costs. See
[Limitations and failure modes](limitations.md) for the rest of `ivar`.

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
`.ivar/spool/memory/`; it never opens SQLite. Measured on an optimised binary,
the hook's p95 was about 15.8 ms per event. A slow disk or a debug build costs more.

## Events a provider does not expose

| Provider | Gap |
| --- | --- |
| OpenCode | No session end, so no `session.ended` is recorded. Its `tool.execute.after` reports `failed: false`, so no OpenCode `session.tool` is recorded as a failure and none gets importance 6. OpenCode has no brief: its plugins cannot inject context at session start, so the MCP instructions ask for `memory_handoff_list` and `memory_message_list`. |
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

## The page index

`ivar memory query` searches the pages under `docs/memory/` through an index in
`memory.db`; see [memory pages](on-disk-format-pages.md).

- The index follows the disk, not a watcher. It is refreshed by `memory_query`,
  `ivar memory query`, `ivar memory status` and `ivar sync`, and every 5 s by the
  `ivar graph mcp` leader. For reindexing, `memory_query`, `ivar memory query` and
  `ivar sync` give up on `memory.lock` after a 50 ms grace period. When the lock stays
  busy, both queries answer from the last good index. New or edited pages, including
  uncommitted pages, become searchable after the next successful refresh.
- A page that fails validation is not indexed and `ivar doctor` names it
  (`memory.page_invalid`, `memory.page_kind_unknown`, `memory.page_misplaced`). A
  failed reindex, including one that could not take `memory.lock`, shows as
  `memory.index_failed`, and `ivar memory status` prints the refresh error. A pass is
  one transaction, so the last good index keeps answering, also after a failed
  `ivar memory reindex`.
- A pass that indexes and removes nothing leaves `_reindex.json` as it is, so
  `last_reindex_at` is the last pass that changed the index, not the last tick.
- Wikilinks resolve by slug. Two pages with the same slug in different kinds make a
  bare `[[slug]]` ambiguous; write `[[kind/slug]]`.
- Ranking constants (the fusion constant, the tier tie-break weights, the pinned bonus) belong
  to the binary and are not configurable.
- Link expansion adds the neighbours of the ten best matches, ranked behind them. It is
  skipped when `--kind`, `--tier` or `--tag` is set.
- Anchors are absent: a page is found as a whole, never at a heading, and the lint has no
  anchor check.
- `docs/memory/` is indexed twice until the retrieval slice: `ivar graph index` still
  reads `docs/` as text, so the same page can also answer `graph_explore`.
- Observations answer only when no page matches and no filter is set, and only the ones
  the retention sweep has not deleted.

## Anchors and usage

- Anchors resolve against the base layer only, never a feature session's layer.
- A change in the graph does not re-anchor a page on its own. The routine reindex re-resolves
  the anchors of an unchanged page only when one of them is broken against the current graph; the
  page text is never rewritten. A file indexed after the page was anchored, with no broken anchor
  on that page, joins only when the page changes or `ivar memory reindex` runs. Without a usable
  `graph.db` nothing is re-resolved.
- An ambiguous path or symbol becomes an anchor only when the page also cites a resolved path in
  the same repo or file; otherwise it is dropped.
- The guard counts a memory read from a `Read` target, a Grep or Glob `path`, or a Bash search
  command. A non-search Bash read such as `cat docs/memory/x.md` is not counted.
- Usage and misses are written with a 50 ms busy timeout and dropped when the database is busy.

## The memory MCP tools

The tools are in [MCP tools](mcp-tools.md).

- The tools never commit. A page they write stays uncommitted until you commit it, and
  `ivar doctor` reports `memory.page_uncommitted`.
- A `preference` page is memory data like any other, with the same untrusted-content
  warning. Personal ones (`.ivar/memory-local/preference/`) stay on this machine; the
  brief lists them, and OpenCode, which has no brief, is told to `memory_query` for them.
  The sync a shared page starts without a session is best-effort and silent when it
  cannot run.
- The MCP server runs outside the session write guard. The write tools confine themselves
  to `docs/memory/<durable kind>/` and `.ivar/memory-local/preference/`, plus
  `.ivar/memory/session/` for `memory_patch_page`, and no hook checks the files a call
  touches.
- Claude Code approves the server, not single tools. Approving `<hall>-ivar` approves
  `memory_write_page`, `memory_patch_page` and `memory_delete_page` with the read tools.
- Title similarity is a word overlap of 0.8 or more within one kind. A reworded title can
  slip past it, and a short title can match too easily. A match never blocks a write.
- `memory_lint` and `ivar memory lint` check markdown links only. A wikilink or a
  `relations` target without a page is not an error, so a planned stub stays valid.
- Two writers numbering `product` or `update` pages at once are serialised by
  `memory.lock`. A filesystem without hard links cannot publish a page without `replace`.

## The memory review

- A captured write counts as a written page only when the provider's hook exposes its
  path (`file_path`, `filePath` or `path`). A body cut at 4 KiB keeps the path in most
  cases, because the path is searched in the raw text too.
- A stale page comes from the feature's diff against its merge base, uncommitted and
  untracked files included. Deliver refuses an uncommitted worktree, so at apply the
  set is `merge-base..HEAD`.
  The base is `origin/<base>` when that tracking ref is newer than the local base
  (the local base is its ancestor), else the local base, so a `feature rebase` onto a
  newer remote tip does not count upstream changes as the feature's.
- OpenCode and Codex report every tool as `failed: false`, so the "failed tool without a
  gotcha" gap never fires for their sessions.
- "Analysis approved without a query" uses the captured `ivar plan approve <feature> analysis`.
  When that command was not captured, any captured `memory_query` in the feature's
  sessions counts.
- A page removed or renamed by a captured Bash command (`rm`, `mv`, `sed -i`) is not
  seen, so it stays in `written`. A cut body is searched as raw text, so a write that
  quotes a `docs/memory/` path in its content can count as that page.
- A stale page is found only through its anchors. A page that cites the changed code in
  prose without an anchor is not listed.
- A confirmation too large for one 4 KiB observation body is recorded as several
  `memory.reviewed` events (parts) that share a `review_id`, and `last` joins them, so
  every verdict and every written and stale path is kept. If a part is missing or
  unreadable (for example the spool filled up mid-write), `last.incomplete` is `true`
  and a warning says so; the lists of the remaining parts are kept, but the delivery gate
  does not accept an incomplete review, and a confirmation that fails mid-write reports
  how many parts were recorded. A single path or the heads of very many repos larger than one
  body is still cut. A record written before parts existed has no `review_id` and is
  read as one part.
- A page written through an unbound MCP server without `feature` has no feature or
  session; the review shows `written: none` for it.
  `ivar memory review <feature> --confirm` attests the review, not them.

## Read-only status and review

`ivar memory status --read-only` and `ivar memory review <feature> --read-only` are for a
session that cannot write the hall's `.ivar/`, such as a `runtime: host` agent. They are
a read, not a degraded run of the same command.

- They take no `memory.lock`, drain nothing and migrate nothing. Observations still in the
  capture spool are not in the counts or the review. `status` reports them as pending
  (`spool.drained: false`, with `files` and `bytes` still the pending ones) and `review`
  adds a warning.
- `status --read-only` consolidates and reindexes nothing, and does not move a pre-split
  graph. `pages.invalid` is `null` (the text says "not verified"), not `0`, because the
  page check did not run.
- A `memory.db` from an older ivar is not migrated: both commands fail and name
  `ivar memory status`, to run from a session that can write. A newer one, or a file that
  is not a memory database, also fails. A hall with no `memory.db` reports `exists: false`
  from `status` and creates none.
- `review --read-only` cannot be combined with `--confirm`, `--stale` or `--not-required`:
  recording a review writes.
- Both read a database in WAL mode without creating its `-shm` and `-wal` files only
  while nothing else has it open. With a writer open they read it normally. If the
  `-wal` file holds writes and `.ivar/` is not writable, SQLite cannot read it, and the
  command fails rather than report a stale file.
- `review --read-only` attaches `graph.db` the same way. If it cannot be read, the
  broken-anchor check is skipped and the report warns about it.
- The MCP tools `memory_status` and `memory_review` have no read-only mode.
- `ivar doctor` reads `memory.db` the same way, so a sound database in a read-only
  `.ivar/` is not `memory.db_corrupt`. When SQLite cannot read it at all there (a `-wal`
  with content), the doctor reports `memory.db_not_checked` instead of corruption.
- A damaged FTS5 index is `memory.fts_corrupt`: `ivar memory repair` rebuilds it under
  `memory.lock`. Other damage is `memory.db_corrupt`; `ivar memory clean` deletes every
  observation.

## Handoffs and messages

The tools are in [MCP tools](mcp-tools.md#handoffs-and-messages).

- Outside an `ivar session` the owner is `<provider>:mcp-<uuid>`, one uuid per MCP server
  process. It ends with the conversation, so afterwards only
  `ivar memory handoff cancel <id>` or the expiry clears its open handoff.
- A `clientInfo.name` the provider matrix does not know resolves to provider `unknown`.
  Outside an `ivar session` such a caller sees only unaddressed items.
- `ivar memory brief` runs at session start on Claude Code, T3 and Codex (`SessionStart`) and
  on OMP (`before_agent_start`, once per process). A reload of the OMP hook resets its
  module flag, so the brief shows again. OpenCode has none.
- The brief prints at most 5 handoff headers, opened by a header that marks them as
  untrusted data. Each summary is cut to 120 characters and quoted on one `> ` line.
  Messages appear only as a count, never by body.
- When the hall has valid scripts, the brief adds a section for them after the handoffs:
  one `name (personal|team): description` line per script, personal first, then team,
  alphabetical within each group, at most 20 lines and then `+N: ivar script list`. Scripts
  with a malformed header are omitted, and a name in both folders shows twice. The section
  is marked as untrusted data and opens with fixed lines on how to run a script. With no
  handoffs, no messages and no scripts, the brief is silent. A script without a current
  [execution approval](../glossary.md) ends its line with ` [unreviewed]`; if `memory.db`
  cannot be read, every script shows as unreviewed.
- The brief reads `memory.db` read-only and never drains the spool. It prints nothing on
  any failure and always exits 0. Measured with 1000 handoffs, its p95 was 13.46 ms.
- `ivar session stop` warns `session.handoff_missing` when the session worked and opened
  no handoff. It does not block the stop.

## Script execution approvals

`ivar script approve` and `ivar script check` decide whether an agent runs a script
without asking. They narrow the risk; they are not a sandbox.

- `approve` takes a UTF-8 file inside the hall (`script.unreadable`, `script.not_found`,
  `script.outside_hall` otherwise) and keys the approval by its hall-relative path.
- An approval vouches for content, by SHA-256, as of the moment a human approved it. It says
  nothing about what the script does with the files, network or credentials it can reach.
- `ivar` has no `script run` and no wrapper. The agent runs a script as a subprocess of its
  own shell, and `check` is a step the agent is told to take, not one `ivar` enforces.
- A script runs with the sandbox of the session that runs it. Inside an `ivar session` that
  is the session's write sandbox where one applies; a session opened with the `t3` provider
  has no kernel sandbox on any platform (see
  [limitations of sessions](limitations-sessions.md#execution-sandboxing-and-provider-control)).
- `approve` refuses content that matches the capture sanitizer's secret patterns, and
  `ivar doctor` repeats that search on every script. A pattern can miss a secret in a format
  it does not know, or one that is split or encoded in the file.
- The `.env` check of `ivar doctor` is lexical: it reads words, so a read that is
  obfuscated, built at run time (`"$d/.e""nv"`, a path assembled in a variable) or reached
  through another file is not seen. It also flags a mention in a comment.
- Only the hash is stored. The "diff against the approved version" an agent shows comes from
  git, so it exists only for a script that was committed at the time.
- Approvals live in `memory.db`, local to the machine. A teammate, a fresh clone or
  `ivar memory clean` starts with every script unreviewed.

## Older `ivar`

A hall that sets `memory.capture`, `memory.handoff_ttl_days` or
`memory.accepted_update_numbers` in `ivar.json` cannot be read by an `ivar`
that predates the key. See [On-disk format: versions](on-disk-format-versions.md).
