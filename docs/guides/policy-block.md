# Policy and instructions in `HALL.md`

`HALL.md` holds the standing instructions of a hall. ivar reads it in two classes:

* **Policy** is always loaded, and never cut, deferred or budgeted away.
* **Instructions** are everything else. A context profile can filter them.

Until `HALL.md` has an `ivar:policy` block, all of it is policy. That is the safe reading, and it
is why a hall without a block cannot filter its instructions.

## The block

```markdown
<!-- ivar:policy:start -->
Never push to `main`. Never print secrets.
<!-- ivar:policy:end -->
```

Everything between the two markers is policy. Each marker goes on its own line. A marker inside
backticks is prose about the marker, not a marker. A block with a missing, nested or unmatched
marker is invalid: ivar leaves `HALL.md` alone and treats the whole file as policy until you fix
it.

No ivar command writes inside a policy block once it exists. The session guard denies agent edits
there. You edit it by hand.

## What belongs in policy

Put a rule in policy when breaking it once is costly, and the agent must see it in every session:

* Safety and security rules: what must never be done, secrets, destructive commands.
* Approval and delivery rules: who signs off, what a change must pass before it ships.
* Hard constraints on the hall: a repo that is read-only, a branch that is protected.

Keep it short. Policy is never deferred, so every line is paid for in every session.

## What is an instruction

Everything else stays outside the block:

* How to build, test and run a repo.
* Conventions, style, and where things live.
* Procedures and how-tos. A procedure you repeat is better as a skill (see `ivar-review-automations`).
* Notes on the project's history or current focus.

A profile can defer or exclude these, and the optimiser can propose moving them.

## New halls and existing halls

* **A new hall.** `ivar init` writes `HALL.md` with an empty block and a one-line explanation. Put
  your standing rules inside it. Nothing to decide.
* **An existing hall.** Nothing is rewritten. `ivar doctor` and `ivar status` show a one-time `info`
  hint when `HALL.md` has no block, then record it in `.ivar/context/policy-hint-shown` (local,
  not committed) so it is not repeated. `--json` never shows it. Wrap your standing rules in a
  block when you want filtering; until then the hall behaves exactly as before. Delete the marker
  file to see the hint again. Once a block exists the hint never shows.

`ivar doctor` also reports `instructions.filtering_unavailable` when a hall declares profiles but
has no block. That finding is separate and unchanged.

Moving existing content into the block is yours to do, or a later optimiser proposal.

See [upgrading](upgrading.md) and the [doctor findings](../reference/doctor-findings.md).
