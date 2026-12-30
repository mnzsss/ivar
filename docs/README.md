# ivar documentation

`ivar` mounts the repos a feature spans into one directory — real git worktrees
on the same branch, opened by one agent session.

Start here, in this order:

1. **[Concepts](concepts.md)** — the model, in five terms and a diagram. Read
   this before typing anything. It is short, and everything else assumes it.
2. **[Getting started](getting-started.md)** — two paths: joining a hall someone
   else set up, or creating one.
3. **[Why not just `git worktree` and a script?](why-not-worktree.md)** — the
   fair question. Answered with what breaks, not with adjectives.

Then, by task:

- **[Day to day](guides/day-to-day.md)** — feature, promote, session, deliver.
  The loop you actually spend your week in.
- **[Planning and execution](guides/planning-and-execution.md)** — the SPDD
  artifacts, the three approval gates, and the Run Receipt lifecycle.
- **[Planning in Linear](guides/linear.md)** — start a feature from an issue, and
  what `ivar` refuses when its text changes.
- **[Choosing a model for each stage](guides/model-routing.md)** — the `workflow`
  setting, fallback and cooldown, and which writer pairs are verified.
- **[Cross-repo contracts](guides/contracts.md)** — `ivar.contracts.json`,
  approving the script, the evidence format and the pilots.
- **[Skills](guides/skills.md)** — sharing skills across the hall and
  materialising them per harness.
- **[Global skills](guides/global-skills.md)** — keep your skills in sync across machines.
- **[Context inspection](guides/context-inspect.md)** ·
  [compare snapshots](guides/context-diff.md), [read session usage](guides/context-report.md),
  [reorganise context](guides/context-optimize.md), [delete context records](guides/context-forget.md) and [evaluate context quality](guides/context-eval.md).
- **[Policy and instructions](guides/policy-block.md)** — what belongs in an
  `ivar:policy` block of `HALL.md` and what is an ordinary instruction.
- **[Upgrading](guides/upgrading.md)** — what moves on its own, what asks you
  first, and what to do when a teammate's `ivar` refuses your hall.
- **[Scheduled agents](guides/scheduled-agents.md)** — run codex, claude or
  opencode on a cron schedule in a sandboxed container.

Reference:

- **[Command reference](reference/commands.md)** — every verb, generated from
  the binary.
- **[On-disk format](reference/on-disk-format.md)** — what is committed, what is
  local, and the migration promise.
- **[Limitations](reference/limitations.md)** — what `ivar` does not isolate, in
  writing, before you hit it.
- **[Glossary](glossary.md)** — every other term, once you need it.

Building on `ivar` itself: [ARCHITECTURE.md](../ARCHITECTURE.md) and
[CONTRIBUTING.md](../CONTRIBUTING.md).
