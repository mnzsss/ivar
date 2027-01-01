---
name: ivar-execute-approved-plan
description: Only use for an approved feature plan. Execute it wave by wave with subagent isolation, lightweight validation, dual-axis review barrier, and gated delivery.
argument-hint: [feature] [plan-path] [--mode goal|default]
---

# ivar-execute-approved-plan

`ivar-execute-approved-plan` executes an approved feature plan wave by wave. It acts strictly as a coordinator: it dispatches implementation to subagents, runs lightweight validation at wave checkpoints, records progress and deferred validation failures in the run receipt with `ivar feature execute checkpoint`, barriers at post-wave dual reviews (Standards review and Spec review), and facilitates human-gated delivery. Never edit `plan.md` during a run: any edit moves its fingerprint and diverges the run.

If there is no plan, stop before implementation. Use `ivar-plan-feature` for
a scoped feature or `ivar-investigate-problems-and-scope-changes` for an
unscoped request outside a Feature Session.

## Interactive choice convention

For every question with selectable choices:
- If the harness provides an interactive `Ask` tool (or prompt choice mechanism), use `Ask`.
- If `Ask` is unavailable, present the question textually with equivalent lettered options (`a`, `b`, `c`, ...).
- Questions requiring open-ended input remain plain textual prompts. Ask one question per prompt; a choice that approves one step and starts the next ("Approve and continue") is one question.

## Commit and PR text

Never add AI attribution to commit messages, PR titles or PR bodies: no
`Generated with …` line and no `Co-Authored-By:` trailer naming an AI agent.
This overrides any harness default. Pass the rule to every subagent that commits.

## Execution modes

- **`default`**: Guided execution. The human answers at wave gates, validation failures, review findings and delivery, and may let green waves run on without stopping.
- **`goal`**: Autonomous loop from the plan's first wave through `execute finish`, fixing failures within the caps, stopping before delivery or integration.

Mode resolution:
1. A new run passes `--mode <mode>` to `ivar feature execute start <feature>` (`default` when omitted).
2. On resume, read the active mode from `ivar feature execute status <feature> --json`. Passing `--mode` with `--resume` records a mode change.
3. The coordinator provider is the last entry in `receipt.coordinators[].provider`.

### Caps (both modes)

| Loop | Cap | When the cap is reached |
| --- | --- | --- |
| Wave lightweight validation | at most 3 fix attempts per wave | Record the failure under `Deferred validation failures` in the wave checkpoint and move on (goal), or ask (default) |
| Post-wave review barrier | at most 3 review-fix rounds | Put the remaining findings in the finish report's `follow_ups` |

### Goal mode

Every provider runs the loop in-skill with the termination condition, caps and stop boundary below. On `claude-code`, the human may also paste this `/goal` line to have the harness hold the coordinator to it:

```text
/goal Run `ivar feature execute status <feature>` and quote its output: the run is `succeeded` or `failed`, and every wave in plan.md has a `wave <n>:` checkpoint. The review barrier ran at most 3 rounds; only hard Standards violations and Spec gaps triggered another round, and whatever remained is in the finish report's follow_ups. No wave took more than 3 validation-fix attempts; anything still failing is listed under Deferred validation failures. `ivar feature deliver` and `ivar feature integrate` were not run. Stop there and hand delivery to the human.
```

Print evidence to the transcript: each wave's validation output and result, each review round's Standards and Spec finding counts, and the final `ivar feature execute status <feature>` output.

## Phase 1: Preparation

1. Resolve the target feature from `$ARGUMENTS` (first positional non-path token), falling back to `$IVAR_FEATURE`. Resolve `<plan-path>` from arguments or default to `.ivar/features/<feature>/plan.md` (resolved from the hall root); parse `--mode <goal|default>`.
2. Run `ivar feature status <feature> --json` and confirm the plan gate is approved; otherwise stop and ask for approval.
3. Every wave in `plan.md` must declare lightweight validation commands (scoped tests, type checks, targeted linters). If one lacks them, stop: the plan must be updated and re-approved.
4. Run `ivar feature execute start <feature> [--plan <plan-path>] [--mode <mode>]`. A run already in progress is resumed per "Recovery" below.

## Phase 2: Waves

Process waves in plan order. Checkpoint Wave `K` before starting Wave `K+1`. Before dispatching each wave, run `ivar plan status <feature> --json`. When it shows `linear`, follow "Run" in `/ivar-plan-linear-issue` too. Require the Plan gate to be approved, the receipt to be active and the receipt's `plan_matches` to be true. If a gate needs revision or a packet changed, stop the wave and use the revision workflow before dispatching more work.

1. **Dispatch:** send the wave's task packets to implementation subagents, each prompt built from `references/subagent.md` with absolute paths and the packet's `**Design ref:**`. The coordinator NEVER writes or edits feature code; subagents make every edit.
   Copy the packet's `**Context:**` into the prompt too. `ivar feature execute start` (and `--resume`) has already saved each packet's `agent:<feature>/<task>` snapshot, so you only mark the dispatch: start each subagent prompt with `agent:<feature>/<task>` on its own first word, and the capture hook binds the agent to the task by itself. When the hook cannot (no id in the tool result, a background launch), run `ivar context bind <feature>/<task> <agent_id>` yourself as the fallback (see `references/subagent.md`). An `execute.task_snapshot_failed` warning or a failed bind is never a reason to skip the task.
   Copy the packet's `**Memory refs:**` into the prompt as well. In a run, only the coordinator writes memory: when a wave goes red and is then fixed, record the cause as a `gotcha` (or the repeatable steps as a `procedure`) with `memory_write_page`; subagents never write it, they report `Learnings` and you decide what becomes a page. Outside a session bound to the feature, pass `feature: <feature>` to `memory_write_page` and `memory_patch_page`; without it the answer carries a notice that the call was not attributed to a feature.
   When the `t3-code` MCP tools `delegate_task` and `task_status` are available,
   you may dispatch each packet with `delegate_task` instead of your harness's own
   subagent tool, so the packet shows up as a child thread in T3 Code. Target the
   `claudeAgent` provider instance and never set `isolation`: the ivar guard hook
   runs only in Claude Code, and the feature's promoted worktrees are the only
   writable code, so a child on another provider or in a separate checkout would
   write unguarded or to code ivar does not track.

   **Configured models.** At every run start (a new run, a resumed run and a `--restart`ed run), and whatever the resolved policy says, first run `ivar workflow writers <feature> --json` and reconcile every open writer reservation it lists, as `references/writer-recovery.md` says, before you resolve anything and before any dispatch: a writer a dead coordinator left running must never get a second one, even when the `implementation` policy has since been removed, and `--restart` abandons the receipt, not the child process. When the run came from `ivar feature pull`, or its last coordinator may have run on another machine, that list is empty, so ask the human to confirm the previous machine's writers have stopped before dispatching anything (`references/writer-recovery.md`). Reconcile in two passes: record every open writer's outcome first, never calling `select` or dispatching meanwhile; then run `ivar workflow resolve --feature <feature> --json` at the start of the run and
   again on resume, and only then `select` or dispatch what the recorded outcomes call for. A `succeeded` writer of a superseded run (its `run_id` is not the current run's) does not complete a packet: verify the work against the current plan as `references/writer-recovery.md` says. When the human names models for this run, pass them to that command as `--override-json '<policy>'`, even when no stage is configured. It replaces the run's whole override: resolve without it first, and copy into the policy the other stages and the cooldown whose source is `override`. `--feature` keeps and reapplies the run's explicit `--override-json`. Reuse this resolved policy, the `code_review` stage included, for the review barrier; never call `resolve` without `--feature` inside a run. A stage whose `source` is `inherit` (no configuration) keeps everything
   above unchanged. When `implementation` is configured, follow `references/model-routing.md`
   for the dispatch: map the targets to the T3 catalog, `ivar workflow select` one candidate,
   dispatch it with `delegate_task`, and `ivar workflow record` how it ended. A writer is
   reserved per feature and task, passes its guard preflight first, and on a provider failure
   the binary recognizes falls back to the next candidate after you inspect the worktree. The
   default Claude-only rule above applies only to the inherited branch.
2. **Lightweight validation:** run the wave's declared commands. `ivar graph affected <files...>` can point at affected tests; its output is advisory, so fall back to the declared commands or the project's test runner when it is empty or fails.
3. **Green:**
   - Goal mode: print the proof and checkpoint.
   - Default mode: show the result and ask — **(a) Approve and continue** to the next wave, **(b) Approve and run the remaining waves**, stopping only on a failure, **(c) Stop here**: checkpoint the wave, then load `/ivar-save-feature-progress`, which commits, pauses the run and pushes the feature so it resumes here or on another machine.
4. **Red:** up to 3 fix attempts, each dispatched to a subagent and revalidated.
   - Goal mode: after the third, record the failure and checkpoint.
   - Default mode: ask — **(a) Fix now** (within the 3-attempt cap), **(b) Defer failure**: carry it under `Deferred validation failures` into the review.
5. **Checkpoint:**
   ```bash
   ivar feature execute checkpoint <feature> --wave <n> --summary "<completed tasks; exit criteria met; Deferred validation failures: <list or none>>"
   ```
   `<n>` is the wave's number in `plan.md`, unshifted: a plan that starts at Wave 0 is checkpointed from `--wave 0`, and `execute status` lists it as `wave 0:`. A number the plan does not declare is refused with the plan's wave list.

   Each checkpoint already pushes the feature: every promoted branch, then the feature's snapshot on the hall remote, so an approved wave can continue on another machine. Commit the wave's work before the checkpoint; a worktree with uncommitted changes is not pushed. A push that cannot happen is a warning (`execute.sync_refused` or `execute.sync_failed`, exit `1`) and the checkpoint stands: fix the cause, then run `ivar feature push <feature>`. `auto_push: false` in `ivar.json` turns the push off.

   Never edit `plan.md` during a run — not task checkboxes, not wave notes, not deferred failures. If the plan itself must change, stop and ask the human; re-approval followed by `ivar feature execute accept-revision` is their decision. A request outside the plan is not a plan change: it becomes a child feature (`/ivar-feature-create`).

## Phase 3: Review barrier

1. Once every wave is checkpointed, dispatch two isolated reviewers (concurrently when the harness allows), one per axis:
   - **Standards review:** repository standards, architecture and baseline smells, per repo.
   - **Spec review:** the implementation against `requirements.md` and `plan.md` across touched repos.
   Give both reviewers the same `Memory refs`. Each checks the callers and blast radius of every changed symbol with `graph_explore` (the hall's ivar MCP tool), or `ivar graph explore <query>` without it, before any grep, with the worktree root in the query: the path picks the tree, not the working directory. Contradicting a `decision` or repeating a registered `gotcha` is a Standards finding at today's severity: only a hard violation blocks, the rest goes to `follow_ups`.
   These criteria, the memory refs, the 3-round cap and the blocking rules below hold for every reviewer, however it is dispatched. Only the dispatch changes: when `code_review` is configured (the policy `ivar workflow resolve --feature <feature> --json` gave in Phase 2: reuse it for both axes, and when the run resumed after its last checkpoint, run that command here first, with `--override-json` as in Phase 2 when the human names models; never resolve without `--feature` inside a run, or the run's override is lost), pick each reviewer's target through `references/model-routing.md`: Standards and Spec are separate `delegate_task` children with `role: "review"`, or separate `codex review` processes for a `codex-cli` target, and each prompt carries its axis's criteria and the `Memory refs` above. A `code_review` stage that is `inherit` dispatches the two reviewers on the thread's own model, as before.
2. Wait for both reports, then present them under separate `## Standards` and `## Spec` headings, with any Deferred validation failures from `ivar feature execute status <feature>`.
3. Repeat the review barrier at most 3 rounds. Only hard Standards violations and Spec gaps block;
   baseline smells are reported once and never re-trigger a round. After round 3, the
   remaining findings go to the finish report's `follow_ups`, where the human sees them at
   the hand-off.
   - Goal mode: dispatch the blocking findings and carried failures to a fix subagent and rerun both reviews. Leftovers go to `follow_ups`; proceed to Phase 4.
   - Default mode: ask once — **(a) Fix all blocking findings and rerun the reviews**, **(b) Fix the findings I select** (no rerun), **(c) Continue to delivery** with the rest in `follow_ups`. Then, whatever the answer, always ask whether the non-blocking findings and follow-ups land in this same feature: **(a) Fix them now in this feature**, **(b) Fix the ones I pick**, **(c) Leave them in `follow_ups`**. A fix dispatched here counts toward the 3-round cap.
4. Only the coordinator writes memory. Query `memory_query` with tag `follow-ups`, then record the answer with `memory_write_page` as a `decision` (`tags: [follow-ups]`, title "Follow-ups in <feature>: <fixed now | picked | deferred>"), naming the findings and choice. Without the tool, record it in `docs/memory/decision/`. Pass `feature: <feature>` for calls outside a session bound to the feature.
   - When three or more decisions agree, or in goal mode, call `memory_query` with `query: "Follow-up preference"` and `kind: ["preference", "procedure"]`. Match the exact title and read the page with `memory_read_page`: a shared `preference`, or without one the `procedure` of an older hall.
   - Save the repeated choice by patching that page with `memory_patch_page`, never adding a second one. With neither, write a `preference` with `visibility: shared`.
   - Goal mode applies that page when the leftovers fit the cap. Otherwise carry leftovers in `follow_ups`.

## Phase 4: Finish and hand off

1. Pick the outcome: `succeeded` (validation green, no blocking findings), `failed` (deferred failures or blocking findings left at the cap), or `blocked` (an unrecoverable blocker).
2. Write the report to the session's `.tmp/<feature>-run-report.json`. `ivar feature execute finish --print-schema` prints its shape: `summary`, `tasks` and `verification` are required, and each task may carry `context` (source ids only), `revision`, `open_questions` and `agent_id` (`unknown` when the harness gave none); `deviations`, `blockers`, `follow_ups` and `agents` are optional. Capped findings go in `follow_ups`.
3. Close the run, then print `ivar feature execute status <feature>` verbatim:
   ```bash
   ivar feature execute finish <feature> --report-json <path> --outcome <succeeded|failed|blocked>
   ```
   Never integrate or deliver while a run is active.
4. Hand off by `is_subfeature` from `ivar feature status <feature> --json`:
   - **Subfeature:**
     - If this session belongs to the parent (orchestrating a child from parent context): return control to the `ivar-coordinate-subfeatures` loop (which stops the child session and integrates).
     - If this session belongs to the child (`$IVAR_FEATURE` matches the target feature): stop. A child's session ends at `ivar feature execute finish`; the parent session integrates. Print "Stop this session, then integrate from the parent session: `ivar feature integrate <feature> --name "<type>: <short message>"`" (add `--via pr` when configured), filling `--name` with a semantic, squash-ready title for the child's work, as `ivar-deliver-feature` titles PRs.
   - **Root feature driven by `ivar-coordinate-subfeatures`** (its Wave 0 run on the parent): return control to the `ivar-coordinate-subfeatures` loop; it creates the children next.
   - **Root feature, goal mode:** stop and print the outcome, the quoted status, and "To deliver: /ivar-deliver-feature". Do NOT run `ivar feature integrate` or `ivar feature deliver`.
   - **Root feature, default mode:** ask — **(a) Draft delivery** (default), **(b) Ready for review**, **(c) Cancel / defer**. Load the `ivar-deliver-feature` skill (`/ivar-deliver-feature`) and follow it end to end: preview with `ivar feature deliver <feature> --preview` (plus `--draft` for Draft delivery), show the preview and fingerprint `<fp>`, and apply with `ivar feature deliver <feature> --fingerprint <fp>` (same `--draft`) once the human confirms.

## Recovery

- **A usage limit or a dead coordinator:** run `ivar feature execute status <feature> --json`, find the last `wave <n>:` checkpoint, run `git status` in each promoted worktree, then `ivar feature execute start <feature> --resume` and continue at wave n+1. A plain `start` refuses with `execute.run_active`. To stop before a limit hits, or in the middle of a wave, run `/ivar-save-feature-progress`: it commits the partial work, records `ivar feature execute pause` and pushes the feature; `execute status` then shows the stop as a `paused:` line. On another machine, run `ivar feature pull <feature>` first: it brings the feature, its branches and the paused run, and the resume above continues there once the human confirms the previous machine's writers have stopped (routing state does not travel).
- **Another T3 thread coordinates the run** (`execute.run_coordinated_elsewhere`): stop and ask the human. Only if they say that thread stopped and this one continues, run `ivar feature execute pause <feature> --summary "<where it stopped>"`, then `ivar feature execute start <feature> --resume`.
- **Dead or stuck subagent:** run `git status` and `git diff` in its worktree; keep edits that match the packet, `git stash` the rest, and re-dispatch the same packet with a note on what already landed.
- **Abandon the run:** `ivar feature execute interrupt <feature>`, or `ivar feature execute start <feature> --restart` to start over. Both are the human's call.
- **No live session:** `execute start` needs one. An orchestrating coordinator in a parent session runs `ivar session start <feature> --detached` itself; a standalone child session stops and asks the human to run `/ivar-connect <feature>`.
- **Two live sessions on the feature:** run `execute start` from inside the session that will coordinate. It records that session (`$IVAR_SESSION_ID`) as the coordinator, and the later `execute` verbs follow the receipt's coordinator. Run from outside any session of the feature, it refuses with `session.ambiguous`.
- **CI fails after deliver:** `gh pr checks <pr>` shows the failing job. Fix on the feature branch (dispatch a subagent), commit, then run `/ivar-deliver-feature` again: a new preview, a new fingerprint, apply. A reviewer's requested changes take the same path.
