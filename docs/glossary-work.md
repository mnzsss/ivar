# Glossary: planning, delivery and context

Part of the [glossary](glossary.md): the terms for planning a feature, delivering
it, and choosing what a session reads.

## Planning

**Requirements · Analysis · Plan** — the three SPDD artifacts, located under
`.ivar/features/<feature>/`. Requirements: what must be true. Analysis: what the code
actually looks like, and the trade-offs. Plan: the design and the concrete
operations that implement it.

**REASONS canvas** — the structure `plan.md` is written in: Requirements,
Entities, Approach, Structure, Operations, Operation details, Norms, Safeguards.
The design sections reference the standing sources and record only this feature's
delta rather than restating them. *Canvas* names the format, not the artifact.

**Operations and Operation details** — the concrete implementation steps in a
plan. `Operations` identifies the work to do; `Operation details` provides the
executor-facing detail. `ivar-plan-feature` (skill) and its references/task-template.md carry the exact shape.

**Approval gate** — an explicit human decision that moves a feature through the
lifecycle. Three exist: requirements, analysis, and plan. Each refuses until the
one upstream is approved, and approving records a fingerprint of the artifact —
so editing an approved artifact invalidates it and cascades downstream.

**Run Receipt** — persistent, provider-neutral execution evidence under
`.ivar/features/<feature>/execution/`, surviving sessions. It pins the approved
plan fingerprint, immutable baseline, exact final snapshot evidence, coordinator
lineage, checkpoints, structured report, and outcome. The provider coordinates
execution and native subagents; the receipt is the local audit and recovery
boundary, not a task scheduler or transcript store.

**Run status** — a receipt is `active`, `blocked`, `diverged`, `succeeded`,
`failed`, or `interrupted`. The first three are non-terminal and hold the
feature's single-run lock. The last three are terminal, archived, and release the
lock. `blocked` waits for a human decision; `diverged` waits for an explicitly
accepted, currently approved plan revision.

**Coordinator lineage** — the ordered Feature Session IDs, providers, and
attachment times recorded for one logical Run. A Run may resume under another
provider, but lineage does not claim continuity of an opaque provider
conversation, transcript, or native-subagent identity.

**Accept revision** — `ivar feature execute accept-revision` adopts a currently
approved plan revision for a diverged run and returns it to `blocked`; the
coordinator then uses `start --resume` to make it active again.

**Plan revision** — a changed plan must be approved again. A diverged Run
Receipt adopts that approved revision through `ivar feature execute
accept-revision` before it can resume.

## Delivering and finishing

**Delivery preview** — the side-effect-free summary from `ivar feature deliver
--preview`: the feature's plan-gate state, and per promoted repo the local
branch, remote, push refspec, PR action, base branch, ordering and blockers.
Apply is gated on two things — the plan gate being approved, and the preview's
fingerprint, which refuses if state drifted. The gate state is part of the
fingerprinted summary, so crossing it is itself drift. A human can waive the plan
gate for a feature that never wrote a plan with `--no-plan "<reason>"` at apply,
recorded as `delivery.plan_skipped`.

**`part of`** — how sibling PRs across repos reference each other. Deliberately
not `depends on`: `ivar` models co-belonging, not dependency, and claims nothing
about merge order. Added in a second pass, because a PR's URL does not exist
before it is created.

**Close** — a feature's normal terminal transition. Stops live executor
sessions, records `outcome` (`delivered`, `integrated`, or `abandoned`) and
`closedAt` in `plan.md`'s frontmatter, and keeps the three plan files. It
refuses while a non-terminal Run Receipt holds the feature's Run lock; when it
can close, it preserves Run Receipt history and legacy evidence. The hall's git
history is the record; there is
 no
separate journal. `integrated` is the child's close: it requires a passing
receipt on every promotion and freezes the whole child with no reopen.

**Parent feature / Child / Subfeature / Leaf** — a feature with a `parent` is a
child; one with none is a root; a child with no children is a leaf. Children are
derived by scanning every feature's single `parent` field — no feature stores a
child list.

**Pristine / reparentable** — a child with no promotion, receipt, plan,
execution, or session state, no close record, and no descendants. Only a
pristine child may be reparented (`ivar feature reparent <child> --parent
<new-parent>`), which rewrites `parent` and the derived `base` in one write;
after any work starts the parent is immutable.

**Integration Via / Strategy** — `via` is `pr` or `local` (never `github`); the
`gh` executable is an implementation detail of `pr`. `strategy` is `squash`,
`merge`, or `rebase`. Precedence per field: CLI override > feature override >
hall default > embedded default (`local`/`squash`).

**Verification Check / Evidence** — a repo's ordered `checks` from `ivar.json`,
run via `bash -lc` in the relevant worktree, stopping at the first failure.
Their results and a fingerprint of the command list are the receipt's evidence.

**Receipt** — the durable record of one repo's integration into its immediate
parent: source SHA, target branch, result SHA, via/strategy, optional PR URL,
and verification evidence. **Fresh** receipts still match live state; **stale**
ones have a moved source, drifted checks, or a result that left the parent's
history; **failed** ones carry failed evidence. Stale or failed receipts block.

**Successful-receipt promotion lock** — a promotion whose receipt records
passing evidence is individually immutable, even when freshness later drifts;
an unreceipted or failed-evidence promotion stays repairable and resumable. The
first receipt of any kind freezes the child's relationship, base, policy, and
promotion membership; `integrated` freezes the whole child.

**Feature deletion** — the destructive teardown: worktrees, state, working documents. A batch
preflight checks write access across every directory in the cleanup tree and
collects all blockers before mutating, so a run that cannot finish does not start.
Feature state is preserved on a runtime failure, making a retry idempotent.

**Feature workspace** — a VSCode multi-root workspace over a whole feature, written
by `ivar feature workspace`. Promoted repos appear as their editable feature-branch
worktrees; every other repo as its read-only default-branch checkout, for context.
The unit reviewed is the feature across repos, not one repo or one PR. Needs no
session.

**Feature view** — an interactive terminal dashboard over a feature's promoted
repos: a sidebar of repos, and a live shell per repo in the right panel, lazily
spawned on first focus. A reserved prefix key handles navigation so every other
keystroke reaches the focused shell.

**Agent** — a file in `agents/` that ivar schedules as a systemd user timer and
runs in a container. See [Scheduled agents](guides/scheduled-agents.md).

**Recurring agent** — an agent with `schedule:`: its timer fires on every match
of the cron expression, and its file stays in `agents/`.

**Agent Task** — an agent with `at:` instead of `schedule:`: it runs once, from its
timer, at an absolute time, and then, once a run succeeds, its file moves to `agents/done/`. It serves
deferred checks. Unrelated to the tasks of a feature plan. See
[Agent Tasks](guides/scheduled-agents.md#agent-tasks).

**Agent run** — one execution of an agent; not a Session.

**Agent run receipt** — the JSON record of one agent run, under
`.ivar/agents/runs/<agent>/`.

## Context

**Context source** — a file, or a region of a file that ivar manages, that an agent can load into its context. Identified as `class:logical-path`, relative to the hall or the repo and never the physical path, and versioned by the sha256 of its content. A generated copy (the view dir's `CLAUDE.md`) records the source it is `derived_from` and is not counted twice. An instruction file that several scopes reach is one source per scope and is counted once.

**Source class** — one of seven kinds of context source: `policy`, `instruction`, `skill`, `tool_schema`, `memory`, `injected` and `external`. The class, with the owner, decides the source's **Trust**.

**Policy block** — a region of `HALL.md` or a repo file between `<!-- ivar:policy:start -->` and `<!-- ivar:policy:end -->`. It is class `policy`: never cut, deferred or budgeted away, and read-only for agents through the file-edit tools (not shell writes). A block may not overlap the `ivar:managed` region. An unmarked `HALL.md` is `policy` for classification only; the guard does not block edits to it.

**Delivery** — how a source reaches the agent: `always`, `path_scoped`, `on_demand` or `native`.

**Deferred source** — a source that is not loaded at session start and is fetched when needed. `policy` is never deferred.

**Stub** — the short entry that stands in for a deferred source until it is loaded: for a skill, its catalog entry without the body.

**Context measurement** — the cost of a source for one provider: bytes (canonical), a token range and a truncation risk. Computed on demand and never written into the file.

**Context load** — what a session or agent actually loaded: the session, agent, provider, how it is known (**Observability**) and when.

**Observability** — how ivar knows about a source or a load: `exact` (ivar read it), `reported` (the provider said so) or `inferred`. A source ivar cannot observe says why.

**Trust** — whether a source's text may give instructions: `authoritative` or `data`. Derived from class and owner, never configured. Memory, injected and vendor or plugin content is `data`, and retrieved content can never become policy.

**Static inventory** — the sources and measurements assembled by
[`ivar context inspect`](guides/context-inspect.md) from local inputs.

**Context snapshot** — inventory metadata saved in the hall's memory database.
Use snapshots to compare source identifiers, content hashes and measurements
across runs. See [Comparing context snapshots](guides/context-diff.md).

**Context funnel** — the progression from configured sources to those
available to the harness, loaded into context and observed in use.

**Unattributed input** — the portion of observed input tokens that the
matching snapshot does not explain. Static inspection reports it as unknown.
