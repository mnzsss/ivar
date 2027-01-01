# Planning and execution

For work too large to hold in one head — or one context window. Three written
artifacts, three approval gates, then provider-coordinated execution.

This is optional. A one-repo bug fix does not need it. Reach for it when the
change spans repos and you want the design settled before code starts.
To keep these texts in a Linear issue, see [Planning in Linear](linear.md).

## From Discovery to Requirements

When a feature comes from a Discovery Session, its confirmed brief is the source
of the planning decisions. The brief records settled decisions and why the
chosen options fit, `### Decisions delegated to the planner`,
`### Decisions that change what gets built`, an owner for each open question
with what its answer could change, and the questions that need research or a
prototype. Work spanning sessions can link a Wayfinder map and its decision
tickets; the map is optional. For a project spanning several repos or
sessions, a reviewer with fresh context reads the draft before you confirm it,
looking for decisions a planner would still have to guess. The brief is kept
with [`ivar discovery`](../reference/commands/discovery.md).

`requirements.md` links the confirmed brief. `analysis.md` records each repo's
effective base, a `### Changes since Discovery` section for decisions that
evidence changed, and `### Observable verification seams` naming the interfaces
where the agreed behavior can be checked. A feature created directly uses the
request and the available evidence instead.

## The three artifacts

```sh
ivar plan create checkout
```

Scaffolds three files under `.ivar/features/<feature>/`:

| file | what it holds |
| --- | --- |
| `requirements.md` | what must be true when this is done |
| `analysis.md` | what the code actually looks like now, and the trade-offs |
| `plan.md` | the design, and the concrete operations that implement it |

They live in the gitignored feature directory so agents inside the session can
create and edit them freely without polluting git history or tripping guard boundaries.

Inside a feature session, the artifacts live two levels above the view dir at
`../../` relative to $IVAR_SESSION_PATH, so an agent confined to the session can
read and edit them directly. `ivar plan status ../../plan.md` run from inside the
session re-derives where the feature is — the gates remain the source of truth.

`plan.md` is written as a **REASONS canvas** — Entities, Approach, Structure, Changes, Verification, Norms, Safeguards. The design sections *reference* the
standing sources rather than restating them, and record only this feature's
delta. Its `## Changes` section organizes the implementation into sequential waves
with a point budget (ceiling 8 points per wave). Each task in a wave is written as an explicit task packet under `.ivar/features/<feature>/tasks/NN-<semantic-name>.md` (or `../../tasks/` from within a session) following a Test-Driven Red → Green → Refactor structure. `ivar plan lint <feature>` checks the packets mechanically first (placeholders, Readers with no `git grep` output, `Create:`/`Modify:` against the repo, a consumer missing its producer in `Blocked by`) and exits `1` while any problem remains. Before the plan gate is approved, a plan-document reviewer subagent evaluates `plan.md` and all task packets for completeness, spec alignment against `requirements.md`, task decomposition, and buildability.

Each packet names the **Requirement or decision** it covers and the **Observable outcome** someone can demonstrate once its dependencies are ready. Prefer vertical slices; a broad refactor can use expand, migrate and contract packets, each with its own outcome and check. The plan's `## Review Focus` maps each requirement or decision to its packet and observable check, and lists the inputs and failure modes the packet tests still miss with the packet that owns them. When a requirement has no owning packet, the reviewer should ask for one before approving; `ivar plan lint` does not check coverage.

Read them back with `ivar plan show checkout requirements`, and see how far along
every feature is with `ivar plan list`.

## The three gates

```sh
ivar plan approve checkout requirements
ivar plan approve checkout analysis
ivar plan approve checkout plan
```

Each gate is a human decision, in order — a gate refuses until the one upstream
of it is approved. Approving records a fingerprint of the artifact's content.

The plan fingerprint covers the normalized plan and its task packets: the
packets' sorted file names and contents are part of what you approve. Adding,
removing, renaming or editing a packet needs a new plan approval, even when
`plan.md` is unchanged. Progress markers (checkboxes and a `✅` on a wave
heading) do not change the fingerprint. A plan with no packets keeps the
fingerprint it had before, so existing approvals of packetless plans still
hold. A plan approved with packets by an older `ivar` did not bind them and
shows as needing revision until you approve it again.

Approving the plan also runs the text checks of `ivar plan lint` on the
packets. Any problem refuses the approval with `plan.invalid_packets`, lists
each finding as `<file>: <code>: <what>`, and leaves the gate pending. The
checks that read repository files (`Modify:` of a missing file, `Create:` of an
existing one, a test in an oversized file) run only in `ivar plan lint`.

That fingerprint is what makes the gates mean something: **editing an approved
artifact invalidates it, and cascades downstream.** Change requirements after
approving all three and analysis and plan fall back to needing review. Nothing
silently proceeds on a design that changed underneath it.

To reopen a gate deliberately:

```sh
ivar plan invalidate checkout analysis    # and everything downstream
```

`ivar plan status <feature|path>` reports the gate state of a feature's plan,
named by the feature or by a file under its directory. It may also
perform a local-only migration of legacy execution evidence; it never changes a
repository or remote.

## Run an approved plan

After the plan gate is approved, start a Run Receipt from a Feature Session:

```sh
ivar feature execute start checkout --plan .ivar/features/checkout/plan.md
ivar feature execute start checkout --plan .ivar/features/checkout/plan.md --mode goal
```

A Run Receipt is persistent local evidence under
`.ivar/features/<feature>/execution/`. At start, Ivar verifies the feature
session and approved plan fingerprint, records an immutable baseline snapshot,
and attaches the current session and provider to the receipt.

Starting, resuming, checkpointing, finishing and accepting a revision each need
the current approval of the whole chain. If an upstream gate (Requirements or Analysis) was edited or
added after the plan was approved, these refuse with
`execute.plan_not_approved` and tell you to run `ivar plan status <feature>`,
reapprove the invalidated gates, then approve the plan. The Run keeps its
pinned plan fingerprint while you do.

The execution lifecycle is coordinated by the `ivar-execute-approved-plan` skill. The active provider acts strictly as coordinator: it reads `plan.md` and `../../tasks/`, executing the plan wave by wave without modifying code directly.

### Models per stage

The optional `workflow` setting picks the provider and model for the plan author, the task writers and the
Standards and Spec reviewers, with ordered fallback and a shared cooldown. A stage left out keeps the
session's own model. `ivar workflow resolve` shows what each stage will use and which layer set it. See
[choosing a model for each stage](model-routing.md).

### Execution modes

`ivar feature execute start` accepts `--mode <default|goal>`. The mode is
recorded on the Run Receipt and reported by `ivar feature execute status`.

- **`default`** — the mode of a new Run when `--mode` is omitted. The
  coordinator stops for a human decision at every wave gate, at every
  validation failure, and when choosing which review findings to fix.
- **`goal`** — the coordinator runs every wave without stopping. It makes up
  to 3 fix attempts per wave for a failing validation, then records the
  failure under Deferred validation failures and moves on. After the waves it
  fixes every Standards review and Spec review finding and reruns both
  reviews, for up to 3 rounds; findings still open go to the finish report's
  `follow_ups`. It then finishes the Run — `succeeded`, or `failed` when a
  deferred failure or finding remains — and stops before
  `ivar feature deliver` and `ivar feature integrate`, handing delivery to
  the human. On Claude Code the skill prints a ready-to-paste `/goal`
  command so the harness keeps the session going until that condition
  holds; on other providers the skill runs the same loop itself.

On `--resume`, omitting `--mode` keeps the Run's recorded mode. Passing a
different mode switches it and records a `mode-changed` checkpoint; passing
the same mode records nothing. `--restart` without `--mode` starts a
`default` Run.

### Guided wave execution lifecycle

1. **Subagent isolation:** For each wave, the coordinator dispatches ONE native subagent per task packet, handing the subagent only its specific task packet context to carry out Red → Green → Refactor steps. Subagents never edit `plan.md`.
2. **Wave lightweight validation:** At the end of each wave, the coordinator runs explicit lightweight validation commands (such as scoped unit tests, type checks, or linters) declared in `plan.md`.
3. **Deferred validation failures:** If a validation check fails, in default mode the human chooses between fixing now (dispatching a fix subagent) or deferring the failure; in goal mode the coordinator makes up to 3 fix attempts, then defers. Deferred validation failures are recorded in the wave's checkpoint summary and carried forward into the post-wave review and correction cycle.
4. **Wave checkpoints:** Passing validation (or deferred failures) records the wave with `ivar feature execute checkpoint`, passing the wave number to `--wave` and its summary to `--summary`. In default mode the coordinator asks for explicit human approval before advancing to the next wave; in goal mode it advances on its own. It never edits `plan.md` during a run, because any edit diverges the run.
5. **Dual-axis review barrier:** After all waves complete, the coordinator dispatches two isolated reviews:
   - **Standards review:** Evaluates code quality, conventions, and repo standards.
   - **Spec review:** Verifies implementation against `requirements.md` and `plan.md`.
   The coordinator barriers on both reports before presenting findings and running the fix loop: human-guided in default mode, automatic for up to 3 rounds in goal mode.
6. **Gated delivery gate:** Delivery defaults to Draft delivery (`--preview`, followed by applying delivery in draft mode). A goal-mode Run stops after `ivar feature execute finish` and leaves delivery to the human.

Ivar does not schedule work, launch headless provider
processes, parse transcripts, or store native-subagent identifiers. Ask a human
directly when a decision needs their input. If newly discovered work lies outside
the approved plan and can be isolated, make it a child Feature rather than
silently expanding this Run.

Check the current receipt at any point:
```sh
ivar feature execute status checkout
ivar feature execute status checkout --history
ivar feature execute status checkout --run <run-id>
```

The default reports the current receipt. `--history` includes archived receipts;
`--run` looks up one current or archived receipt by ID. Use either `--history` or
`--run`, not both.

### States and recovery

| status | meaning | next step |
| --- | --- | --- |
| `active` | A coordinator is attached and work is in flight. | Finish, resume after an interruption, or restart. |
| `blocked` | The coordinator stopped for a human decision. | Resolve it, then resume. |
| `diverged` | The plan fingerprint changed while the Run was active. | Approve and accept the intended revision, then resume. |
| `succeeded` | The coordinator reported success and evidence was recorded. | Inspect history or close the feature when its normal close conditions are met. |
| `failed` | The coordinator reported failure and evidence was recorded. | Inspect history; start a new Run if appropriate. |
| `interrupted` | A non-terminal Run was deliberately replaced or legacy state was imported. | Inspect history; start a new Run if appropriate. |

`active`, `blocked`, and `diverged` are non-terminal. They hold the feature's
single-Run lock, so another coordinator cannot start a competing Run. `succeeded`,
`failed`, and `interrupted` are terminal: the receipt moves to the immutable
archive and releases that lock.

To continue an `active` or `blocked` receipt, attach the current Feature Session:

```sh
ivar feature execute start checkout --plan .ivar/features/checkout/plan.md --resume
```

A logical Run can resume with a different provider — for example, begin with
Claude Code and continue with OpenCode. Ivar records the ordered session/provider
lineage, but no provider conversation, transcript, or native-subagent identity
is carried across. The current coordinator must reconstruct its working context
from the approved plan, receipt, repository state, and its current session.

The receipt also records the T3 Code thread of a coordinator that ran in one.
While a run is `active`, another T3 thread is refused by `execute start
--resume`, `execute checkpoint`, `execute finish` and a writer `workflow select`,
so two threads never coordinate it. Continue in the recorded thread. If it
stopped and you decide to continue in this one, pause and resume:

```sh
ivar feature execute pause checkout --summary "<where it stopped>"
ivar feature execute start checkout --resume
```

To deliberately end a non-terminal receipt and begin again:

```sh
ivar feature execute start checkout --plan .ivar/features/checkout/plan.md --restart
```

The prior receipt becomes `interrupted` and is retained in history.

### Finish with evidence

When the coordinator stops, it writes a structured JSON report and finishes the
receipt:

```sh
ivar feature execute finish checkout --plan .ivar/features/checkout/plan.md \
  --report-json /tmp/ivar-run-report.json --outcome succeeded
```

The report must include a non-empty `summary`, at least one task (`title`,
`status`, and `result`), and at least one verification result (`command`,
`status`, and `summary`). It may also record provider-neutral agents,
deviations, blockers, and follow-ups. Do not put provider transcripts or
provider-native identifiers in it.

`--outcome` accepts `succeeded`, `failed`, or `blocked`. A successful or failed
finish atomically records the structured report and final snapshot evidence,
then archives the terminal receipt. A blocked finish preserves the receipt and
its evidence for recovery. Ivar compares the plan and its task packets to the
pinned fingerprint at every checkpoint, finish, and resume: if they changed, the
receipt becomes `diverged`, the command refuses with `execute.plan_diverged`
("the plan or its task packets changed while this run was active"), and a
submitted report is kept without accepting its outcome.
`ivar plan status` prints "the plan or its task packets changed since this run
was authorised" for the feature's Run Receipt whenever its bundle no longer
matches; `ivar feature execute status` prints it only while that Run is not finished.

### Accept a changed plan

A changed plan must pass the plan gate again. For a `diverged` receipt, first
confirm that the revised plan remains the intended scope, then accept it:

```sh
ivar plan approve checkout plan
ivar feature execute accept-revision checkout --plan .ivar/features/checkout/plan.md
ivar feature execute start checkout --plan .ivar/features/checkout/plan.md --resume
```

Accepting a revision records the old and new fingerprints in a checkpoint and
moves the receipt to `blocked`; it does not restart execution by itself.

## Continue on another machine

A feature's working documents are local, but they can travel to your other
machines. Its portable files (`feature.json`, `discovery.md`, the three
artifacts, `tasks/`, `planning/{approvals,linear}.json`, `execution/` and
`review/comments.json`) are committed as a snapshot on
`refs/ivar/features/<feature>` of the hall's own remote
([ADR-0013](../adr/0013-feature-snapshots-travel-on-a-hall-ref.md)). Sessions,
integration work, locks and logs never travel.

On the machine you are leaving:

```sh
ivar feature push checkout
```

`ivar feature push <feature>` pushes every promoted repo's feature branch, then
the snapshot. It opens no pull request. It refuses while a promoted worktree
has uncommitted changes (`feature.push_dirty`), and when the snapshot or a
branch moved on the remote since this machine last pushed or pulled it
(`feature.push_remote_moved`). `--force` replaces what that run read, and
nothing newer. To stop in the middle of a wave, run `/ivar-save-feature-progress`
instead. It commits the partial work in each promoted worktree, records a
pause on the active Run (`execute pause`), and pushes.

On the other machine:

```sh
ivar feature pull checkout
ivar session start checkout
```

`ivar feature pull <feature>` writes the snapshot into
`.ivar/features/<feature>/`, rewrites the Run Receipt's paths for this hall,
and promotes every repo onto the feature branch. It refuses local changes not
yet pushed (`feature.pull_local_changes`), including commits or edits in a
repo promoted only on this machine, unless you pass `--force`, and it
refuses a child feature whose parent is not here (`feature.pull_parent_absent`).
A repo promoted here that the pulled feature no longer promotes is a
`feature.pull_promotion_dropped` warning; its worktree stays on disk.
An active or paused Run continues from its next wave through `/ivar-execute-approved-plan`,
which runs `ivar feature execute start <feature> --resume`. The other
machine's sessions are not resumed. Approvals travel with the snapshot, and
each gate still checks its artifact's fingerprint.

You rarely need to push by hand during execution. Every wave checkpoint
(`execute checkpoint`) pushes the feature, and a push that fails is a warning
that never undoes the checkpoint. `ivar hall sync` pushes the snapshot of every
feature already pushed that changed, never a branch and never a feature's
first snapshot. `"auto_push": false` in `ivar.json`
turns both off. `ivar feature list --remote` lists what the hall's remote
holds, and `ivar sync` reports features there that this machine lacks or that
moved ahead. A snapshot that cannot be fetched is left out with a
`feature.remote_snapshot_unreadable` warning, and the others still list. Cleaning up or deleting a feature removes its ref from the hall's
remote, even one another machine pushed and this one never pulled; when the
remote cannot be reached the feature is still removed, with a
`feature.ref_delete_failed` warning. Renaming a feature moves its ref.

## History, migration, and close

Receipts are local state, but their archive is durable history: terminal Run
Receipts are never deleted merely because the feature closes. `ivar feature
close` refuses while a non-terminal receipt holds the Run lock, then preserves
both the current execution history and imported legacy evidence.

When opening older local state, Ivar imports a legacy execution record once into
immutable evidence. A legacy completed run keeps its known outcome; any legacy
non-terminal state becomes an `interrupted` receipt because its old scheduling
state cannot be resumed by a provider-native coordinator. The original legacy
record is retained in the archive for audit.

## Repository context

The hall's standing instructions live in the committed `HALL.md`, which also
carries a **Repository relationships** region maintained by `/ivar-relations`:
human-confirmed sentences describing which registered repos belong together.
The planning workflow reads `HALL.md` at the start of Analysis and follows the
linked topics of potentially affected repos; execution and delivery re-check the
context at their start, but `ivar` itself neither parses nor enforces the prose.
