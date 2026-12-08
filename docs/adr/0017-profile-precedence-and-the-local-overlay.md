# ADR-0017 — Profile precedence and the local overlay

- **Status:** accepted
- **Date:** 2026-12-08

## Context

A hall wants to say which skills, sources and tools a session sees, and a user wants to narrow that for their own work without editing a committed file. Two layers can disagree, and the answer must not depend on file order, on who ran the command, or on a setting nobody can trace. One rule is not negotiable: `policy` context is never cut.

## Decisions

### D1 — Three layers, in a fixed order

The hall (`ivar.json`, `context.profiles`) is read first, then the local overlay (`.ivar/local.json`, gitignored), then the explicit `--profile`. The first two define profiles; the last only chooses which one resolves. The profile is chosen by `--profile`, else the local `default_profile`, else the hall's `context.default_profile`, else the implicit `all`.

### D2 — A layer only restricts or adds

A local layer may add a profile the hall lacks, and may narrow a hall profile of the same name field by field: an `allow` list can shrink, a `deny` list can grow, an `allow` may drop what a `deny` names, `ivar_tools` can shrink, and `extends` cannot change. A change that would widen is an error (`profile.widens`) naming the setting, never a silent no-op. Rejected: letting the last layer win, which lets a personal file undo a team decision.

### D3 — `extends` goes one level deep, and narrows

A profile may extend one other profile, which may not extend another (`profile.extends_depth`), itself (`profile.extends_cycle`) or something undefined. The child inherits what it leaves out and narrows what it sets, by the same rule as D2. Rejected: arbitrary depth, which makes the origin of a setting a search.

### D4 — `all` is implicit, reserved and the default

`all` restricts nothing and cannot be defined, so a hall that declares no profile behaves exactly as before and keeps the snapshot hash it always had. An invalid or unknown name blocks `session start` before any view dir is created.

### D5 — `policy` is never dropped

`SourceClass::is_protected` is asked at the one place a profile decides whether a source loads. A list that names `class:policy`, or the id of a source that is all policy, is refused (`profile.drops_policy`). An `allow` list that omits policy still loads it.

### D6 — Every setting carries its origin, and the hash does not

A resolved setting records the layer and profile it came from (`hall:lean`, `local:lean`); `ivar context profile` prints them. The hash is over the profile's name and values only, with lists sorted and deduplicated, so two halls that resolve to the same choice hash alike and resolution is deterministic. The hash goes into each session snapshot.

### D7 — Names are checked before the session exists

Every name a resolved profile cites is checked against the hall: skills against `.ivar/skills` and `.ivar/skills-local`, sources against the static inventory, MCP servers against `ivar.json`, and `ivar_tools` against the named groups (`context`, `graph`, `memory`). Tool names inside a third-party server cannot be known without connecting to it, and ivar does not, so those are not checked.

### D8 — A session changes profile only by reconnecting

`session start --profile` sets it; `session reconnect --profile` (the existing `session connect`) is the only thing that changes it, and records the new name and a new snapshot. A plain reconnect or resume never does.

## Consequences

- `ivar.json` moves to v6; the step changes no data, so `ivar migrate --rollback` restores v5 byte for byte while no v6 setting is in use.
- The snapshot stores a hash, not the settings (ADR 0014 keeps derived data to ids and hashes). Reproducing the configuration means resolving the same layers; `ivar context profile` prints the hash to compare.
- Resolving a profile does not yet change what a provider loads. Materialising it is a later step, and `inspect` still measures the unfiltered inventory.
