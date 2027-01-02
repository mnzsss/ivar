# Limitations of memory

The limits of the page index, the memory MCP tools, the memory review, handoffs and
script approvals. What session capture does not record is in
[Limitations of session capture](limitations-capture.md). See
[Limitations and failure modes](limitations.md) for the rest of `ivar`.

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
- A query with no words (no text, blank, or only `*` and quotes) is not a search: it
  [lists the pages](mcp-tools-memory.md#listing-pages) that pass the filters, pinned first,
  then by file modification date, then by path, at most 20. The date is that of the file
  on this machine, the only one the index has. In a new clone every file can carry the
  same date, so the order falls back to the path.
- Wikilinks resolve by slug. Two pages with the same slug in different kinds make a
  bare `[[slug]]` ambiguous; write `[[kind/slug]]`.
- Ranking constants (the fusion constant, the tier tie-break weights, the pinned bonus,
  the `follow-ups` prior that demotes pages tagged `follow-ups` unless the query or
  `--tag` names them) belong to the binary and are not configurable.
- A search answers in three groups: the durable pages the text search found, then the
  `session` pages it found, then the pages only a link brings in. A `session` page comes
  after every durable match, also when it is pinned or has the word in its title.
- Inside each group the order is the score, then the tier, then the path. The score follows
  the page FTS (BM25 weights title 10, tags 1, body 1) in reciprocal-rank fusion with k=60,
  times the pinned bonus 1.1 and the `follow-ups` prior 0.82. Nothing else scores.
- The text search keeps the 50 best durable matches and, apart from them, the 50 best
  `session` matches, so one group never crowds out the other. A page below the 50 of its
  group is not counted as found by the text.
- Words are stemmed with the English `porter` stemmer, so `review`, `reviews` and `reviewing`
  find `reviewed`. It is made for English: words in other languages, Portuguese included,
  match almost only as written (case and accents aside).
- Link expansion adds the neighbours of the ten best matches only as a tail: they come
  after every FTS hit, never reorder them and add nothing to their score. It is skipped when
  `--kind`, `--tier` or `--tag` is set.
- Anchors are attached to each hit and listed with it, but they do not weigh in the
  score and do not bring pages into the result. A page is found as a whole, never at a
  heading.
- `docs/memory/` is indexed twice until the retrieval slice: `ivar graph index` still
  reads `docs/` as text, so the same page can also answer `graph_explore`.
- Observations answer only when no page matches a search and no filter is set, and only the
  ones the retention sweep has not deleted. A list never carries them.

## Anchors and usage

- Anchors resolve against the base layer only, never a feature session's layer.
- A change in the graph does not re-anchor a page on its own. The routine reindex re-resolves
  the anchors of an unchanged page only when one of them is broken against the current graph; the
  page text is never rewritten. A file indexed after the page was anchored, with no broken anchor
  on that page, joins only when the page changes or `ivar memory reindex` runs. Without a usable
  `graph.db` nothing is re-resolved.
- An ambiguous path or symbol becomes an anchor only when the page also cites a resolved path in
  the same repo or file; otherwise it is dropped.
- An unqualified word in backticks, such as `title`, `Skipped` or `MAX`, may be ordinary prose.
  If it is all lowercase, capitalized or all uppercase, it anchors to a symbol only when the
  page also anchors to the defining file, even for a unique definition.
  The next reindex under the updated rules drops old anchors that lack this evidence.
  To keep a symbol anchor, cite the defining file or use a code form such as `title()`
  or `Page::title`.
- The guard counts a memory read from a `Read` target, a Grep or Glob `path`, or a Bash search
  command. A non-search Bash read such as `cat docs/memory/x.md` is not counted.
- Usage and misses are written with a 50 ms busy timeout and dropped when the database is busy.

## The memory MCP tools

The tools are in [MCP tools](mcp-tools-memory.md).

- The tools never commit. A page they write stays uncommitted until you commit it, and
  `ivar doctor` reports `memory.page_uncommitted`.
- A `preference` page is memory data like any other, with the same untrusted-content
  warning. Personal ones (`.ivar/memory-local/preference/`) stay on this machine; the
  brief lists them, and OpenCode, which has no brief, is told to `memory_query` for them.
  When preferences disagree on the same point, the current user request takes
  precedence, followed by required shared, personal, then other shared pages.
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

## Preference change notices

Claude Code, Codex, OpenCode and OMP receive preference changes on the next
allowed tool call with room for the notice. A shell edit the guard did not
recognize can produce a notice for the agent that made it. Switching sessions
starts from the pages live in the new session. In Codex, trust the hook as
you would for repository instructions. In OMP, run `ivar sync` to install the
updated hooks.

Claude Code, Codex and OMP remember a proposed page write for ten minutes.
During that interval a colleague's edit to the same page can be mistaken for
the agent's own change and go unreported.

Set `IVAR_REMOTE_PREFERENCES=1` before starting the agent to enable remote
checks. Remote notices require `auto_commit`, `auto_push`, an upstream branch and Git
2.31 or newer. An unreachable remote yields no new notices. An SSH key that
requires a touch or approval can ask for it at each check. Run `ivar hall sync`
to bring the pages into the hall. Until then each new subagent gets the notice
once.

## The memory review

- A captured write counts as a written page only when the provider's hook exposes its
  path (`file_path`, `filePath` or `path`). A body cut at 4 KiB keeps the path in most
  cases. Bodies written since the structured cut are still JSON, with `"truncated": true`;
  the raw-text search of the path only matters for older rows, whose cut body is invalid JSON.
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
  seen, so it stays in `written`. An old cut body (invalid JSON) is searched as raw text, so a write that
  quotes a `docs/memory/` path in its content can count as that page.
- A stale page is found only through its anchors. A page that cites the changed code in
  prose without an anchor is not listed.
- The review never lists an `update` page or a `decision` tagged `follow-ups`, in `stale`
  or in `preexisting_broken`: they record what a past delivery did. A rule written in one
  of them that still holds, and that the diff contradicts, is not pointed out.
- A confirmation too large for one 4 KiB observation body is recorded as several
  `memory.reviewed` events (parts) that share a `review_id`, and `last` joins them, so
  every verdict and every written and stale path is kept. If a part is missing or
  unreadable (say, a full spool), `last.incomplete` is `true` and a warning says so; the
  remaining parts are kept, but the delivery gate refuses an incomplete review, and a
  confirmation that fails mid-write reports how many parts were recorded. A single path
  or repo-heads list larger than one body is still cut. A record from before parts
  has no `review_id` and is read as one part.
- A page written through an unbound MCP server without `feature` has no feature or
  session; the review shows `written: none` for it.
  `ivar memory review <feature> --confirm` attests the review, not them.

## Read-only status and review

`ivar memory status --read-only` and `ivar memory review <feature> --read-only` are for a
session that cannot write `memory.db`, such as a `runtime: host` agent. They are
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
- `ivar doctor` reads `memory.db` the same way, so a sound database in read-only
  `.ivar/` is not `memory.db_corrupt`. When SQLite cannot read it at all there (a `-wal`
  with content), the doctor reports `memory.db_not_checked` instead of corruption.
- A damaged FTS5 index is `memory.fts_corrupt`: `ivar memory repair` rebuilds it.
  Other suspected damage is checked again on a fresh read-only connection using normal SQLite
  locks and a consistent transaction. Confirmed damage is `memory.db_corrupt`; `ivar memory clean`
  wipes it. An operational failure during confirmation is `memory.db_not_checked`; retry when
  the database is accessible.

## Read-only evaluation

`ivar memory eval run <file> --read-only` takes no memory lock and skips draining the
spool, migrating the database, consolidating sessions and reindexing pages. It uses
the same ranking and scoring as a normal run. An edited page is measured in its
indexed version without a staleness warning.

The command requires an existing `memory.db` with the current schema. It reports
`memory.read_only_outdated` for an older schema and `memory.db_unavailable` for a
missing database. The same SQLite WAL limitations as for read-only status and
review apply.

## Handoffs and messages

The tools are in [MCP tools](mcp-tools-memory.md#handoffs-and-messages).

- Outside an `ivar session` the owner is `<provider>:mcp-<uuid>`, one uuid per MCP server
  process. It ends with the conversation, so afterwards only
  `ivar memory handoff cancel <id>` or the expiry clears its open handoff.
- A `clientInfo.name` the provider matrix does not know resolves to provider `unknown`.
  Outside an `ivar session` such a caller sees only unaddressed items.
- `ivar memory brief` runs at session start on Claude Code, T3 and Codex (`SessionStart`) and
  on OMP (`before_agent_start`, once per process). A reload of the OMP hook resets its
  module flag, so the brief shows again. OpenCode has no brief: its plugins cannot inject
  context at session start, so the MCP instructions ask for `memory_handoff_list` and
  `memory_message_list`.
- The brief prints at most 5 handoff headers, opened by a header that marks them as
  untrusted data. Summaries are cut to 120 characters and quoted on one `> ` line.
  In resolved Claude Code and Codex feature sessions, summaries of displayed,
  unaddressed Hall handoffs are deferred when the complete compact output, including
  its read-on-demand hint, is smaller in bytes. Otherwise the original output is used.
  Feature and explicitly addressed handoffs retain their summaries. Use
  `memory_handoff_list` with `hall: true, limit: 5` to read visible Hall summaries;
  match the ID from the brief. Messages appear only as a count, never by body.
- When the hall has valid scripts, the brief adds a section for them after the handoffs:
  one `name (personal|team): description` line per script, personal first, then team,
  alphabetical within each group, at most 20 lines and then `+N: ivar script list`. Scripts
  with a malformed header are omitted, and a name in both folders shows twice. The section
  is marked as untrusted data and opens with fixed lines on how to run a script. With no
  handoffs, no messages and no scripts, the brief is silent. A script without a current
  [execution approval](../glossary.md) ends its line with ` [unreviewed]`; if `memory.db`
  cannot be read, every script shows as unreviewed.
- For Claude Code, Codex, OMP and T3, in a valid hall (one with an `ivar.json`), outside CI and without
  `IVAR_NO_UPDATE_CHECK`, a release build adds a constant update-offer instruction after the
  sync warning, even with no database or capture off. It asks the agent to run
  `ivar upgrade-notice check --json` and to install only after an explicit human reply
  (see [upgrading](../guides/upgrading.md)). OpenCode, which gets no brief, receives the same
  text in the MCP `initialize` instructions. Showing it depends on the client delivering the
  context and the agent following it; resumed turns and subagents are told to skip it.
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
