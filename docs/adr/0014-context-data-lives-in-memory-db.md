# ADR-0014 — Context Data Lives in `memory.db`

- **Status:** accepted
- **Date:** 2026-12-07

## Context

Context inventories are compared over time, so ivar has to keep them. Telemetry
and the history of findings will follow. ADR-0007 gives a hall two databases:
`graph.db`, rebuilt from the checkouts at will, and `memory.db`, primary data
that only `ivar memory clean` deletes. An inventory cannot be rebuilt once the
files changed, so it does not belong in `graph.db`.

## Decisions

### D1 — Derived tables in `memory.db`, with retention

Snapshots, telemetry and findings history are tables of `memory.db`, added by
its own migrations. Existing tables keep their shape. A snapshot taken at session
start is kept 30 days; a named one is kept until deleted.

### D2 — Never content

The tables hold source ids, content hashes, sizes, token ranges and the basis of
each count. No file content, secret or absolute path is stored in the database.
[ADR-0018](0018-request-captures-live-in-local-files.md) amends this decision
for request captures, which live in local files.

### D3 — The rows are the token cache

A count is looked up by content hash and basis (method, encoder, family and
factors version) in the source rows of the snapshots. A separate cache table would
repeat the same data and need its own retention.

Each distinct source is one row, linked from every snapshot that holds it, because
most of a snapshot repeats the previous one. A row is deleted with the last
snapshot that links to it, and the hourly sweep compacts `memory.db` when much of
the file is free.

### D4 — The user can delete it

`ivar context forget` deletes what the module stores, without touching the rest
of `memory.db`.

## Consequences

- An older `ivar` refuses a `memory.db` migrated to the new schema, as with every
  memory migration.
- A count survives only while a snapshot holds it, so a diff between two methods
  can read `incomparable` where an earlier one did not.
