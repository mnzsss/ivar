# ADR-0018 — Request captures live in local files

- **Status:** accepted
- **Date:** 2026-12-13
- **Amended by:** [ADR-0019](0019-a-hall-capture-proxy-for-harnesses-ivar-does-not-launch.md)

## Context

A captured model request can contain system prompts, tool schemas, messages
and file contents. [ADR-0014 D2](0014-context-data-lives-in-memory-db.md#d2--never-content)
keeps content out of the context database. Comparing estimated context with
what the harness sends requires a place to keep these requests temporarily.

## Decisions

- Captured content lives in files under `.ivar/context/captures/<session-id>/`
  in the hall. The hall's `.ivar/*` rule ignores them. Capture directories and
  files are created owner-only (0700 and 0600, respectively).
- Only derived values such as sizes, hashes and token counts may live in
  `memory.db`. M5 adds no capture tables and computes derived values on read.
- Captures are eligible for deletion after 7 days, deleted at the next
  `ivar session start`. A session directory ages from its newest capture file,
  and retention skips active sessions. Purge errors warn without blocking
  session start.
- Capture is opt-in per user. The committed `ivar.json` cannot enable it.
  Auth headers are never written.
- `ivar context forget --captures` deletes all capture session directories.
  `ivar context forget` includes captures when run without category flags.

This amends ADR-0014 D2 for request captures only.
