# Plan template

Synthesize into the REASONS canvas — the sections `ivar plan create`
scaffolds in `plan.md`:
- **Frontmatter** — `repos:` lists every hall repo this plan edits. `ivar plan approve <feature> plan` refuses names absent from `ivar.json`, and `ivar session connect` promotes the listed repos once the plan is approved. Read-only context repos stay out of the list.
- **Entities** — domain model, delta only
- **Approach** — the chosen design, and what was rejected
- **Structure** — file/module organization
- **Interfaces** — the signatures each packet produces or consumes, as a table
  (`| Signature | Produced by | Consumed by |`, task numbers in the last two
  columns). Locked before any packet is delegated; every consumer must also
  wait for its producer in the wave tables' `Blocked by`
  (`ivar plan lint` refuses a missing dependency).
- **Changes** — implementation organized into sequential waves (`### Wave N — <outcome>`)
  with point budget (`**Budget:** 0 / 8 points`, ceiling 8 per wave), prerequisites, a
  task table (`| Task | Points | Blocked by | Outcome |`), and exit criteria.
  When the work splits into parallel subfeatures, Wave 0 lands everything two
  children would both edit (dependency manifests, routes, theme, shared registries)
  on the parent first.
  Prefer vertical slices that each demonstrate an outcome through an observable
  interface. For a broad refactor that needs a transition, expand to add the
  compatible path, migrate its readers, and contract after verifying the old
  path has no remaining readers. Give each stage its own outcome and check.
- **Lightweight validation** — per-wave executable commands verifying observable contracts.
- **Review Focus** maps requirements and decisions to their packets and checks.
  List plausible inputs and failure modes that the packet tests still miss.
  Name the owning packet and the interface that can show the expected outcome.
- **Verification** — the checks that demonstrate the change is complete.
  Each build or test check must be at least as wide as the readers the
  packets declare: a check narrower than its blast radius reports green
  while a reader outside it breaks. A reader no command can check — prose
  stating a count, a fixture — is verified by reading it.
- **Norms** — coding conventions this feature follows. Every behavioural task is Test-Driven (Red → Green → Refactor).
- **Safeguards** — things to watch out for

Use `graph_explore` (the hall's ivar MCP tool), or `ivar graph explore <query>` without it, to check direct and transitive consumers, relation paths, and blast radius when populating task readers, interfaces, and safeguards. Fall back to direct source grep and file reads only when that evidence is absent, empty, or unmodeled.

`plan.md` is frozen once approved: any edit, even ticking a box, sends the
gate back to needs-revision. Progress and deferred failures live in
`ivar feature execute checkpoint`, never in this file.

When Requirements and Analysis exist, reference them near the top of the
canvas (for example `Requirements: ../../requirements.md
(approved).`) rather than repeating their content.

## Skeleton

```markdown
---
repos: [<repo>, ...]
---
# Plan

The REASONS canvas: explain the implementation, its constraints, and how it
will be verified. Every behavioural task is Test-Driven — Red → Green → Refactor.

## Entities

Domain model, delta only.

## Approach

The chosen design, and what was rejected.

## Structure

File and module organization.

## Interfaces

| Signature | Produced by | Consumed by |
| --- | --- | --- |
| `fn exact_name(arg: Type) -> Type` | 1 | 2 |

## Changes

The implementation, split into sequential waves.

### Wave N — <outcome>

**Budget:** 0 / 8 points
**Prerequisites:** none

| Task | Points | Blocked by | Outcome |
| --- | ---: | --- | --- |
| `tasks/01-<semantic-name>.md` | 1 | — | <outcome> |

#### Lightweight validation

- `<exact command>` — <observable contract checked>

#### Exit criteria

- Lightweight validation passes.
- Executed points ≤ 8.

## Review Focus

Map each in-scope requirement to the packets and checks that cover it. Use a
decision link for work driven by an accepted decision, or the agreed outcome
from the request when the short path has neither artifact.

| Requirement or decision | Packet | Observable verification |
| --- | --- | --- |
| R-EXPORT | `tasks/01-export.md` | Run the export command against a populated fixture and open the generated CSV. |

List the relevant inputs or failure modes the packet tests still miss:

| Input or failure | Expected outcome | Owning packet | Observable interface |
| --- | --- | --- | --- |
| Export with no records | A CSV with headers and no data rows | `tasks/01-export.md` | The generated file after running the export command |

During review, add missing checks to their packets and reference them here.
An uncovered requirement with no owning packet needs a packet before approval.

## Verification

List the checks that demonstrate the change is complete.

## Norms

Conventions this feature follows. Every behavioural task follows Red → Green → Refactor.

## Safeguards

What to watch out for.
```
