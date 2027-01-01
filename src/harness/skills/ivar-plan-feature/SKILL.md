---
name: ivar-plan-feature
description: Plan a scoped feature before implementation when no approved plan exists. Guide requirements, analysis, the plan and approval gates.
---

# Plan

`/ivar-plan-feature` runs the SPDD planning process for a feature. It has three planning
phases, each followed by a human approval gate.

The feature to plan is the one the user named; when none was named, fall back
to `$IVAR_FEATURE`; with neither, ask which feature to plan. Every `<feature>`
below is that resolved name.

When the work starts from a Linear issue, load `/ivar-plan-linear-issue` first:
it opens the feature from the issue and says what changes in these phases.

## Prerequisites

- You must be inside a **Feature Session** (`IVAR_FEATURE` must be set).
- In that session a repo the feature has not promoted is read-only and shows
  the feature's **base view**, not necessarily the default branch — see
  Phase 2.
- The feature must exist (`ivar feature list`).
- Start a new SPDD flow with `ivar plan create <feature>` to scaffold the
  planning artifacts. Name a subset — `ivar plan create <feature> plan` — to
  scaffold only that one; see "The short path" below for when that is
  appropriate.
- Resolve the model policy before drafting anything: run
  `ivar workflow resolve --json` once, now, and keep its `plan` stage for
  every drafting step below. When the feature already has an execution run
  (a plan revised during a run, as `ivar feature execute status <feature>`
  shows), run `ivar workflow resolve --feature <feature> --json` instead, so
  the run's persisted override applies; resolving without `--feature` is only
  for a feature without a run. When the human names models for this plan or
  run, pass them to that command as `--override-json '<policy>'`, even when no
  stage is configured. With `--feature` it replaces the run's whole override:
  resolve without it first, and copy into the policy the other stages and the
  cooldown whose source is `override`. When `plan` is configured (its `source` is not
  `inherit`), each draft is written by a read-only **plan author** dispatched
  as `references/model-routing.md` describes (this skill ships its own copy),
  with `role: "design"`. You write the artifact from what the author returns,
  run the lint and conduct every gate yourself. A `plan` stage whose `source`
  is `inherit` keeps the thread's own model, as before. The plan-document
  reviewer in Phase 3 runs independently of its author and is not routed
  through `plan`.

## Process Overview

The planning lifecycle has three artifacts and three approval gates:

```
Requirements → [approve requirements] → Analysis → [approve analysis] → Plan → [approve plan] → Execution
```

Each artifact lives under `.ivar/features/<feature>/`. Inside a feature
session the feature directory sits two levels above the view dir, so the artifacts
are reachable at `../../` relative to `$IVAR_SESSION_PATH` (or by relative filename
when working from the feature directory). Once an artifact is approved, changing
it cascades invalidation to downstream artifacts.

Full SPDD — all three artifacts, all three approvals — is the default and the
right choice whenever there is a real decision to review. An artifact that is
never written is not a gate, though: `ivar plan approve` only requires the
upstream artifacts that actually exist on disk. See "The short path" below
before deciding to skip Requirements or Analysis.

## The short path

For a change with no real design risk — a typo fix, a one-line config change,
a version bump — writing Requirements and Analysis is pure overhead. Skip
straight to Plan:

1. `ivar plan create <feature> plan` scaffolds only `plan.md`.
2. Write it, following Phase 3 below.
3. `ivar plan approve <feature> plan` succeeds on its own: with
   `requirements.md` and `analysis.md` absent, there is no upstream gate left
   to block it.

This only holds while those two files stay unwritten. The moment either is
written, it blocks `plan approve` exactly as it would in full SPDD, until it
is approved too — the escape is "never written," never "written and ignored."
`ivar plan create <feature> requirements analysis` is the upgrade path back to
full SPDD from here: it writes only the artifacts you are missing.

Writing either file back is what ends the short path, and it ends it
immediately: an approved Plan gate whose upstream artifact has just appeared
unapproved drops to `needs-revision`, and `ivar feature deliver` refuses until
you approve the new artifact and re-approve the plan. That is the same rule
`plan approve` enforces, applied to an approval already granted — the tool will
not report a gate approved that it would now decline to grant.

Do not use the short path for anything with real design risk: a new module
boundary, a schema or API change, a new external dependency, anything that
touches more than one repo, anything you would want a teammate to weigh in on
before it is built. That work earns the full three artifacts. Nothing
technical enforces this beyond judgement — `plan create` writing all three by
default is the only guard, and the rest is on you.

## Phase 1: Requirements

1. Research the feature and its context (repos, existing code, user needs).
   When those do not settle a point, research outside the hall too (the web,
   GitHub, papers, trying tools in the session's `.tmp/`). Before searching,
   resolve the discovery search preference (`discovery-external-search`, or
   any preference page that governs discovery searches) as
   `ivar-investigate-problems-and-scope-changes` step 3 describes. Consider
   only pages that apply to each repo the search would serve. When the repos
   are unknown, consider only unscoped pages. For each affected repo, prefer
   required shared pages, then personal pages, then ordinary shared pages.
   Use the newer page only to break a tie within the same tier. Search a
   source without asking only if every affected repo allows it in "search
   and report" mode. Follow step 3 for "ask me each time" and for asking
   once and saving the answer when no applicable preference is found or
   the lookup fails.
   Read the confirmed `../../discovery.md` when present. Follow its links to
   decisions relevant to this feature.

2. Write the Requirements artifact to `../../requirements.md` (relative to `$IVAR_SESSION_PATH`).
   With a configured `plan` author (see Prerequisites), it drafts the text
   first; you write the file. Include:
   - Functional requirements (R-* IDs: R-LOGIN, R-AUTH, etc.)
   - Non-functional requirements (performance, security)
   - Constraints
   - A link to the confirmed Discovery brief when present. For a feature
     created directly, use the request and available evidence as context.

3. **Gate.** Show the requirements and ask: **(a) Approve and continue** to
   Analysis, **(b) Revise**. On (a), call `ivar plan approve <feature> requirements`
   and start Phase 2 in the same turn.

## Phase 2: Analysis

1. Consult memory before analyzing. Run `memory_query` for the affected repos,
modules and the theme, filtering by `decision`, `gotcha`, `procedure` and
`product`; when the tool does not exist, run
`ivar memory query "<theme>" --kind decision --kind gotcha --kind procedure --kind product --json`.
Read the pages that apply and record them in a "Conhecimento prévio" section of
`analysis.md`: title, kind, path and what applies to this work. When nothing
applies, say so. When the lookup fails, write "memória indisponível" and go on:
a failed lookup never blocks approval of this artifact.

   Then read `HALL.md` for the relations only. Select the relations involving
potentially affected Repos, follow only the linked topics, and record the
relevant context in `analysis.md`. Offer `/ivar-relations` only when cited code
evidence contradicts, extends, or obsoletes the prose, and deferring that review
never blocks approval of this artifact. This checkpoint never edits `HALL.md`;
`/ivar-relations` is the only writer of the relation region.

2. With approved Requirements as context, analyze the codebase to determine:
   - Affected modules (repo + path + impact level)
   - Trade-offs between approaches
   - Risks and mitigations
   - Recommendations
   
   Start with the graph, before searching or reading files: query `graph_explore` (the hall's ivar MCP tool), or `ivar graph explore <query>` without it, to inspect repo-qualified relations, provenance, confidence, entry points, and bounded dependency flow. Put the absolute path of `$IVAR_SESSION_PATH/<repo>` in the query, so the answer comes from the base view below: the path picks the tree, not the working directory. Only when that answer is stale, empty, unsupported, or unavailable, fall back to source search and file reading. Graph evidence is advisory: it supplements source inspection and never creates, approves, or bypasses an approval gate.
   
   **Analyse against the base view.** In a feature session, a repo the
   feature has not promoted is viewed at the feature's effective base: the
   worktree of the nearest ancestor feature that promotes it; else the root
   feature's `--base` branch (when it differs from the default branch);
   else the repo's default branch. `ls -l $IVAR_SESSION_PATH/<repo>` shows
   which — the link ends in `.ivar/repos/<repo>/<branch>`. Read code, plan
   paths and commands against that view, and record each analysed repo's
   base (branch, and the ancestor feature when it is one) in `analysis.md`,
   so the plan is reviewed against the tree execution will start from. If
   the session warned `session.base_absent`, the base branch was not found
   and the view fell back to the default branch — say so in `analysis.md`.
3. Write the Analysis artifact to `../../analysis.md` (relative to `$IVAR_SESSION_PATH`).
   With a configured `plan` author (see Prerequisites), it drafts the text
   first; you write the file. Record each repo's effective base. If a confirmed brief exists, add
   `### Changes since Discovery` and link the decisions that changed. For
   each change, state what evidence changed the decision and which requirements
   it affects. For a feature created directly, compare with the approved
   Requirements. If the finding changes scope, behavior, or acceptance, return
   to the Requirements gate before proposing Analysis approval. Carry other
   unresolved questions into the phase that can answer them.

   Under `### Observable verification seams`, name the interfaces where the
   project can verify the agreed behavior. Prefer an existing interface and
   identify the outcome a check there can observe.

4. **Gate.** Show the analysis and ask: **(a) Approve and continue** to the
   Plan, **(b) Revise**. On (a), call `ivar plan approve <feature> analysis` and
   start Phase 3 in the same turn.
   When the Analysis is approved, record one `decision` per trade-off you chose: `memory_write_page` with `kind: decision`, or, when the tool does not exist, write `docs/memory/decision/<slug>.md` with a `title` and `tags` frontmatter, the options considered and why one won. Outside a session bound to the feature, pass `feature: <feature>` to `memory_write_page`; without it the answer carries a notice that the call was not attributed to a feature.

## Phase 3: Plan

1. Synthesize the REASONS canvas following `references/plan-template.md`.
   With a configured `plan` author (see Prerequisites), it drafts the canvas
   and each wave's packets; you write `plan.md` and the packets.

2. Write the Plan artifact to `../../plan.md` (relative to `$IVAR_SESSION_PATH`). Set its `repos:` frontmatter to every repo the plan edits — never context-only repos.

3. Generate task packets into `../../tasks/NN-<semantic-task-name>.md` following `references/task-template.md`.

   Prefer vertical slices. Each packet names the **Requirement or decision**
   it covers and the **Observable outcome** someone can demonstrate once its
   dependencies are ready. For a broad refactor that needs a transition, use
   expand, migrate, and contract packets with observable exit criteria for
   each stage. Draft the `## Review Focus` coverage table before generating
   packets. Before review, add plausible inputs and failure modes the packet
   tests still miss.

   Before delegating any packet to a child agent, lock the **Interfaces** table
   in `plan.md` (every signature a packet produces or consumes, with its
   producer and consumers; see `references/plan-template.md`). When you
   delegate, `references/packet-brief.md` is mandatory: fill it in and give it
   to the child, and generate the packets wave by wave. Run `ivar plan lint
   <feature>` after each wave and fix what it reports before generating the
   next.

4. Run `ivar plan lint <feature>` and fix every problem it reports before calling the reviewer. It exits `1` with one coded warning per problem and `0` when the packets are clean.

   Then dispatch a plan-document reviewer subagent to review `../../plan.md` and `../../tasks/`.
   **Run it on the smallest capable model this harness offers, never the
   coordinator's.** The pass reads finished documents against a checklist, so
   it does not need the model that wrote them. On Claude Code, set the subagent
   tool's `model` to `haiku`, and to `sonnet` only when `haiku` cannot hold the
   plan. On OpenCode, dispatch through an agent whose configured model is that
   provider's small tier; when only the default agent exists, use it and say so
   in the report. On omp, dispatch the task through its smallest configured
   model role (e.g. `smol`), falling back to the default and saying so. Report the model you ran, so nobody has to guess whether the
   review fell back to the coordinator's.

   For the graph check in Blast Radius, its prompt names the absolute path of
   `$IVAR_SESSION_PATH/<repo>`, to put in the query: the path picks the tree,
   not the working directory.

   The subagent evaluates the plan against `requirements.md` (the spec) across these categories:

   | Category | What to Look For |
   |---|---|
   | Completeness | TODOs, placeholders, incomplete tasks, missing steps |
   | Spec Alignment | Plan covers `requirements.md` (the spec), no major scope creep |
   | Requirement Coverage | Trace each in-scope requirement or accepted decision through the Review Focus table to a packet and its observable check |
   | Observable Outcome | Given its listed dependencies, each packet can demonstrate the stated behavior or migration milestone on its own |
   | Task Decomposition | Tasks have clear boundaries, steps are actionable |
   | Buildability | Could an engineer follow this plan without getting stuck? |
   | Blast Radius | Every packet has a Readers section holding real `git grep -n` output run without a pathspec; no caller that `graph_explore` (or `ivar graph explore <query>`) reports for the symbol is missing from it; each reader's constraint is named; the Verification checks are at least as wide as those readers, and a reader no command can check is verified by reading it |
   | Literal Code | Step 1 shows the test's source, never a description of it; Step 3 shows the exact call or signature at each point that decides behaviour; every described step carries `**Sketch:**` whose reason states why literal code is inappropriate there — a marker with a generic or absent reason is an issue |

   Check Review Focus against the packet tests. For each relevant uncovered
   input or failure, name the affected requirement or decision, the scenario,
   the expected outcome, the owning packet, and the interface where a check
   can observe it. Report a missing packet as a coverage issue. When revising,
   put the new check in the owning packet and reference it in Review Focus.

   Reviewer output format:

   ```
   ## Plan Review
   **Status:** Approved | Issues Found
   **Issues (if any):**
   - [Task X, Step Y or Review Focus, requirement ID]: [specific issue] - [why it matters]
   **Recommendations (advisory, do not block approval):**
   - [suggestions]
   ```

   Calibration: approve unless there are serious gaps; minor wording and "nice to have" suggestions do not block approval. When the reviewer raises issues, update the plan/tasks and re-review, at most twice. If the second re-review still reports Issues Found, list what remains and hand it to the human gate in step 5.

5. **Gate.** Show the plan, task packets, and plan review status, and ask:
   - **(a) Approve and continue** — execute with `/ivar-execute-approved-plan` in default mode.
   - **(b) Approve and continue in goal mode** — `/ivar-execute-approved-plan --mode goal`.
   - **(c) Approve only** — stop after approval.
   - **(d) Revise.**

6. On (a), (b) or (c), call `ivar plan approve <feature> plan`.

## Execution

Start `/ivar-execute-approved-plan` only when the human picked (a) or (b) at the Plan gate;
that one answer approves the plan and starts execution. Never start it on your
own. After (c), the human runs `/ivar-execute-approved-plan` when ready.

That workflow executes the plan wave by wave and records each approved wave in
the run receipt with `ivar feature execute checkpoint`, leaving `plan.md` untouched.
Editing `plan.md` after approval, even to tick a box, sends the gate back to
needs-revision.
