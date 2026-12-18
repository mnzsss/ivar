# Reorganising context

`ivar context optimize` proposes where knowledge should live (policy,
instruction, skill, memory, automation), shows the exact edit as a diff and
applies only the proposals you approve. It never writes a repo file and never
runs `git reset`.

## See the proposals

```sh
ivar context optimize            # same as --dry-run
ivar context optimize --json     # schema ivar.context.optimize/1
```

Each proposal shows:

- **origin** and **destination**: hall-relative paths, with the inventory
  source id when there is one, and whether the destination exists;
- **reason**: why, ending in the usage that ranks it (`usage: unknown` when no
  telemetry is stored);
- **evidence**: finding codes and source ids, never file content;
- **edit**: a unified diff, only when one unique, safe edit fixes the finding.
  Otherwise the proposal is a *recommendation* (`applicable: false`).

Listing changes no hall, memory or config file. It reads the findings in
process without recording them in the findings history, and it never imports
telemetry: missing evidence is reported, not collected. The one thing it
writes is the proposal files, under `.ivar/context/proposals/<id>.json` (local,
ignored by git). Listing again replaces the earlier deterministic proposals and
keeps the semantic ones that `ivar doctor --semantic` saved.

### What the binary proposes

| Finding | Proposal |
| --- | --- |
| `context.reference_broken` on an instruction file with one `@import` of the missing file | edit: remove that line |
| `context.reference_broken` on a memory page | recommendation: fix or remove the citation |
| `context.duplicate` | recommendation: keep the canonical source; a generated copy is never the target, and with no unique `derived_from` link nothing is chosen for you |
| `context.size` | recommendation: move detail into a skill |
| `context.scope_overlap` | recommendation: merge the files |
| `context.data_imperative` | recommendation: a standing rule belongs in an `ivar:policy` block |
| `context.unused` | recommendation: remove the MCP server from `ivar.json` or deny its tools in a profile (destination kind `config`), or remove the skill |

Policy as a destination is always a recommendation. No proposal edits inside an
`ivar:policy` block. A repeated procedure belongs in an automation: the
`ivar-review-automations` skill handles it; the binary has no evidence of repetition to
propose it from.

## Semantic findings

The binary proves; the `ivar-audit-context-rules` skill judges. `ivar doctor --semantic` runs the skill through
your own agent over the canonical sources and reports `context.conflict`,
`context.scope_too_broad` and `context.stale_semantic` as hypotheses with a confidence (see
[doctor findings](../reference/doctor-findings.md#semantic-findings---semantic)). The proposals it
returns use the format above with `layer: "semantic"`, are saved next to the deterministic ones,
and are listed by `ivar doctor --semantic`. They go through the same apply rules: policy regions,
generated files and repo files are never written, and a decision page is never edited or deleted:
a superseded decision stays as history. A conflict is never resolved for you.

## Apply what you approve

```sh
ivar context optimize --apply <id> [<id>...]
```

On a terminal it asks per proposal and shows the diff. Without a terminal it
refuses unless you pass `--yes`, and exits 1. Exit 0 means everything you
selected was applied and validated; exit 1 means something was refused or
failed, or validation found a new problem.

Before anything is written for a proposal, ivar checks that:

1. the proposal file matches its id;
2. every source file still has the recorded sha256, and the destination still
   exists (or not) as recorded. A change refuses the proposal: run
   `ivar context optimize` again;
3. the target is an authored hall file: not `ivar.json`, `.git`, `.env`,
   provider config, a generated root `AGENTS.md`/`CLAUDE.md`, a symlink or
   anything outside the hall;
4. every `ivar:policy` block and the `ivar:managed` region is byte for byte
   the same after the edit. `HALL.md` with no explicit policy block is all
   policy and is not edited.

A hall file is written atomically after a copy to
`.ivar/context/proposals/backup/<id>/<path>`.

### Repo files become plan drafts

A proposal that targets a repo file is never written there. Name an existing
feature and ivar writes a plan draft instead:

```sh
ivar context optimize --apply <id> --feature <name>
```

The draft is `.ivar/features/<name>/context-proposal-<id>.md`. It is never
written over an existing file. Review it with `ivar-plan-feature` and make the change in
a feature session.

## After the apply

ivar re-runs the read-only checks the hall already has (references, skills,
generated-file drift, through `ivar doctor` in process, without recording).
It never regenerates or materialises anything. The report lists applied,
refused and failed proposals, the validation result and, for each file written,
the command that restores it. A validation that finds a new problem is
reported as failed and the exit code is 1; the report never calls a partial
result complete.

## Recovery

Every mutating step has a way back. Run these from the hall root.

| What happened | How to recover |
| --- | --- |
| A hall file was replaced | `cp -p -- .ivar/context/proposals/backup/<id>/<path> <path>` (the report prints it) |
| The apply created a hall file | `rm -- <path>` (the report prints it) |
| A plan draft was written | delete `.ivar/features/<name>/context-proposal-<id>.md` |
| A proposal was refused for a changed source | nothing was written; run `ivar context optimize` again |
| Validation failed | restore the files above, or fix the new finding named in the report and run `ivar doctor` |
| A write failed halfway | the report lists the files already replaced and their restore commands |

`ivar context forget` with no flag also deletes `.ivar/context/proposals/`,
**backups included**. Restore first if you still need one.

[Command reference](../reference/commands/context.md#ivar-context-optimize)
