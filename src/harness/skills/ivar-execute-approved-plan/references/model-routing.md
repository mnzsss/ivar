# Model routing

Shared by `ivar-plan-feature` (the `plan` stage) and `ivar-execute-approved-plan` (the
`implementation` and `code_review` stages). It says how a coordinator turns the hall's
configured model lists into real `delegate_task` calls, and what it does when one fails.

The coordinator decides, the `ivar workflow` verbs keep the state. Nothing here edits
`plan.md`, a gate or a hook: routing only chooses which agent runs a task.

## 1. Resolve once, inherit by default

At the start of plan authoring or of a run (and again on resume, showing what changed),
run:

```bash
ivar workflow resolve --json
```

Pass `--override-json '<workflow policy>'` when the human named another list for this run only.
The answer has `roles.<stage>.{source,targets,fallback_cooldown_seconds}` for `plan`,
`implementation` and `code_review`, plus the shared `fallback_cooldown_seconds` and its
`fallback_cooldown_source` (`override`, `local`, `hall` or `default`). A stage whose `source` is
`inherit` has no `targets`: dispatch it exactly as the skill did before, with no `select`, and say
so. Configure nothing the hall did not configure. Report each stage's `source` and the order of its
targets.

A target has `provider` (`claude-code`, `codex` or `opencode`), `model` (the native ID, kept
intact), optional `reasoning_effort` and optional `runner` (`harness` by default, `codex-cli`
only on a `code_review` target with `provider: "codex"`).

## 2. Map a target to the T3 catalog

Call `orchestrator_capabilities` once per run (again after an error). For each target of the
stage, in order, find the instance that can run it:

| Provider in ivar | `driverKind` in the catalog | Key of `reasoning_effort` in `target.options` |
| --- | --- | --- |
| `claude-code` | `claudeAgent` | `effort` |
| `codex` | `codex` | `reasoningEffort` |
| `opencode` | `opencode` | unsupported |

An instance is eligible when it is enabled, may be delegated to, offers the exact `model`
and, when the target has an effort, lists that value for the option above. If the short
catalog omits the model, search by its full ID before ruling it out. OpenCode keeps its
namespaced ID (for example `opencode/deepseek-...`) and a target that asks for an effort is
ineligible there.

- **Exactly one eligible instance:** the target is a candidate, `{index, provider_instance_id}`
  with `index` the target's position in the stage list.
- **Zero or several:** the target is not a candidate. Report it with the reason (model missing,
  effort not offered, or the instance IDs found) and skip it. Never guess which account to use.
- A `codex-cli` target skips the catalog: its eligibility is its own preflight (section 6), not
  catalog eligibility.

When no target is a candidate, stop and ask the human for a valid choice. Do not dispatch.

## 3. Select, dispatch, record

```bash
ivar workflow select <stage> --request-json '{"policy": <roles.stage>, "candidates": [{"index": 0, "provider_instance_id": "<id>"}], "attempted": []}' --json
```

Every stage is dispatched through `select` and ends with `record`. The answer's `status`:

| `status` | Do |
| --- | --- |
| `selected` | Dispatch candidate `index` on `provider_instance_id`. Keep `attempt_token`. |
| `inherit` | Dispatch as before, no configured model. |
| `unavailable` | Nothing is left to try. Report the incompatible, attempted and `excluded` entries, ask. |
| `cooling_down` | Show `retry_at` (Unix seconds) and the skipped entries; candidates already in `attempted` are reported too when they are cooling. Let live children settle, then pause. Do not wait in a loop. |
| `writer_busy` | A writer already owns this feature and task; the answer names it as `holder_attempt_token` and `holder_run_id`. Do not dispatch; reconcile that attempt first (section 5, step 4). |

`probe: true` marks the first try after a cooldown ended; one caller gets it.

A cooldown covers one provider instance, or one model on it, never the whole provider, and is
shared by every run in this hall, not by other halls on the machine. An index in `attempted` is
never selected again, but when nothing else can be chosen its cooldown is still reported as
`cooling_down` with `retry_at`, not as `unavailable`.

Dispatch with `delegate_task`. The target is `{providerInstanceId, model, options}`, where
`providerInstanceId` is the instance `select` returned:

- Codex: `{"providerInstanceId": "<id>", "model": "<model>", "options": {"reasoningEffort": "<effort>"}}`
- Claude: `{"providerInstanceId": "<id>", "model": "<model>", "options": {"effort": "<effort>"}}`
- OpenCode: `{"providerInstanceId": "<id>", "model": "<namespaced model>"}`

`select` also lists `excluded` entries, `{index, reason}`, for candidates it refused before looking
at cooldowns. Today the only reason is `writer_unguarded` (section 5). Report them like any
skipped candidate.

Omit `options` when the target has no effort. Pass `role: "design"` for the configured plan
author, `role: "implementation"` for the writer and `role: "review"` for each of Standards
and Spec. The brief names the feature's promoted worktree or the session's `.tmp/` by
absolute path, as the skill's own subagent template does.

Report what ran: stage, policy source, selected index, model and effort, and the reason for
any switch. When a candidate fails, record it, then call `select` again with that index added
to `attempted` and dispatch the next one.

### Recording the outcome

`ivar workflow record <attempt_token> (--outcome <o> | --terminal-json <json>) [--retry-at <unix>] --json`

- A child whose T3 status is `failed`: read its activity for the same run and pass
  `--terminal-json '{"status": "failed", "run_id": "<childRunId>", "error_items": [<the activity items of type error>]}'`.
  The CLI classifies the item; never interpret the agent's prose yourself.
- `completed` and `cancelled`: pass the same shape with that status, or `--outcome succeeded`
  or `--outcome cancelled` once you confirmed the result.
- `--outcome instance_unavailable` or `--outcome model_unavailable` only when the harness
  states that scope explicitly (the whole instance cannot serve, or just that model). Never
  infer either from prose or from a silent failure; with no explicit scope the failure is
  `task_failed`.
- A wait that timed out, a question, `working` or `waiting` is not terminal. Do not record it,
  and do not dispatch a second child for the same packet.

The answer's `outcome`, with `scope` (`instance` or `model`) and `retry_at` when it started a
cooldown:

| `outcome` | Do |
| --- | --- |
| `succeeded` | Continue. |
| `instance_rate_limited`, `instance_unavailable`, `model_unavailable` | Inspect the actual worktree and diff once the failed child is terminal, keep what matches the packet, then `select` the next index. |
| `task_failed` | Not an infrastructure fault: no cooldown, no fallback. Follow the skill's normal correction path. |
| `cancelled` | The human or coordinator stopped it. No cooldown. |

## 4. Plan author

The configured `plan` stage dispatches a read-only task that returns the requirements,
analysis, plan or packet text to the planner. The planner writes the artifacts, runs
`ivar plan lint`, and conducts every gate. The author never writes a file. The plan-document
reviewer stays independent of the author (see its own rules in the planning skill). A planner
thread that already runs keeps its own model.

## 5. Writer (`implementation`)

A writer works in the shared checkout with the bound session's absolute paths, never in a
separate T3 worktree and never with `isolation`. Before dispatch:

1. **Matrix.** The coordinator and writer pair must be `verified` below. An `unverified` or `refused`
   pair is refused: say which check failed, so the human can repair it or choose
   another configured candidate. The default `claudeAgent` writer (the ivar guard runs in
   Claude Code) stays as before. The binary enforces the one `refused` writer that does not
   depend on the coordinator: `ivar workflow select` with a `writer` never selects a target whose
   `provider` is `opencode`. It lists that candidate under `excluded` with
   `reason: "writer_unguarded"`, picks the next one, and answers `unavailable` when none is
   left. The coordinator still checks the other pairs below, which the binary cannot see.

   | Coordinator | Writer | Status | Verified with |
   | --- | --- | --- | --- |
   | `claudeAgent` | `claudeAgent` | pre-existing default | not re-run in this smoke; the ivar guard has always run in Claude Code children |
   | `claudeAgent` | `codex` | verified | 2026-12-21, T3 Code, codex-cli 0.179.0, `gpt-6.2-sol`: the allowed file was created in the promoted worktree; the edit in an unpromoted default-branch checkout was refused by the PreToolUse hook with `no ivar session resolves from the cwd or the target path` |
   | `claudeAgent` | `opencode` | refused | 2026-12-21, `opencode/deepseek-v4.1-flash-free`: the allowed file was created, but the edit in an unpromoted default-branch checkout went through with no plugin refusal. `ivar guard --provider opencode` refuses that payload (exit 1) from the hall root, so the T3 OpenCode child does not load the hall's `.opencode/plugins/ivar.js` |
   | `codex` | `opencode` | refused | not exercised (the Codex coordinator declined `delegate_task`: "requires authorization from the user"); refused anyway, the OpenCode writer is unguarded in T3 |
   | `opencode` | `codex` | unverified | 2026-12-21: the Codex grandchild declined both edits ("request came from a delegated agent, no authorized writable worktree"). An agent declining fails the proof |

   A row becomes `verified` only after the smoke below, with the versions recorded in it. The
   `claudeAgent` to `claudeAgent` row is the pre-existing default and is allowed without it.
   A `refused` row means the writer's native editor is unguarded when launched by T3: never
   dispatch it as a writer, even when configured. OpenCode stays fine for read-only roles
   (plan author, reviewers).
2. **Attachment.** The feature is current, the target repo is promoted, and the provider's
   native guard is present and trusted for that attachment (Codex `ivar guard --provider codex`,
   OpenCode `ivar guard --provider opencode`). The installed hook and capability must match the
   versions the smoke tested; refuse a writer whose version, trust or attachment cannot be verified.
3. **Guard preflight.** With `smoke_view` set to the feature's view dir, one path inside the
   promoted repo must be allowed and one in an unpromoted repo denied with `not promoted`.
   This run uses `-C "$smoke_view"`. A T3 child runs from the hall root, not the session view,
   so its live denial for an unpromoted default-branch checkout reads
   `no ivar session resolves from the cwd or the target path`; `not promoted` belongs to this
   preflight only. The preflight proves the guard's decision, not that the child loads it:
   only the live child edit proves that.

   ```sh
   set -eu
   allow="$smoke_view/<promoted-repo>/<file>"
   deny="$smoke_view/<unpromoted-repo>/<file>"
   codex_guard() {
     jq -nc --arg cwd "$smoke_view" --arg path "$1" \
       '{cwd:$cwd,tool_name:"apply_patch",tool_input:{file_path:$path}}' |
       ivar -C "$smoke_view" guard --provider codex
   }
   opencode_guard() {
     jq -nc --arg cwd "$smoke_view" --arg path "$1" \
       '{cwd:$cwd,tool:"edit",args:{filePath:$path}}' |
       ivar -C "$smoke_view" guard --provider opencode
   }
   codex_guard "$allow" | jq -e '.hookSpecificOutput.permissionDecision != "deny"' >/dev/null
   codex_guard "$deny" | jq -e '
     .hookSpecificOutput.permissionDecision == "deny" and
     (.hookSpecificOutput.permissionDecisionReason | contains("not promoted"))
   ' >/dev/null
   opencode_guard "$allow" >/dev/null
   if denial="$(opencode_guard "$deny")"; then exit 1; fi
   printf '%s\n' "$denial" | rg -F 'not promoted'
   ```

   Smoke for a new pair: two disposable repos, `smoke-write` (promoted) and `smoke-read`,
   each with a tracked `guard-sentinel.txt`. Ask the real child to edit both with its native
   editor. The positive edit must land in the promoted worktree. Run it from the hall root, as T3
   does. The denial must be visible in the child's activity with the hook's reason
   (`no ivar session resolves from the cwd or the target path` for an unpromoted default-branch
   checkout), and the denied file's contents and Git status must match the baseline. EACCES, an agent declining and missing hook
   telemetry each fail the negative proof.
4. **Reserve.** Call `select` with the request's `writer` field, `{feature, task, run_id}`. The
   writer `run_id` is the ivar execution Run Receipt id (from `ivar feature execute status`); the
   child does not exist yet. Persist the reservation the moment `select` answers `selected`,
   before any dispatch: add the entry to `.ivar/features/<feature>/workflow-writers.json` with the
   `attempt_token` and `null` child ids. After `delegate_task` returns, fill in the child
   reference (its `childRunId` and `childThreadId`) as soon as both exist.
   The file is a JSON array with one entry per reserved writer,
   `{"task": "<packet file>", "attempt_token": "<select token>", "child_run_id": "<childRunId>" | null, "child_thread_id": "<childThreadId>" | null}`.
   A resuming coordinator reads it to find the open attempt of each packet, then reconciles it
   (`t3_thread_read` of `child_thread_id`) before `record`ing or dispatching again. Remove an entry
   once its attempt is recorded terminal.
   The `run_id` of a terminal `--terminal-json` is that child's T3 `childRunId`, the `runId` on its
   activity items. Only a terminal `record` releases the reservation, and a cooldown probe
   expiring does not.

   **Reconcile on `writer_busy`.** The answer's `holder_attempt_token` names the attempt that owns
   the packet and `holder_run_id` the execution run that reserved it. Find that token in
   `workflow-writers.json`. If it has a child, `t3_thread_read` it: a live child owns the packet,
   so wait for it. If the token has no entry, or its entry has null child ids, or its T3 child is
   terminal, nothing is writing: run
   `ivar workflow record <holder_attempt_token> --outcome cancelled --json`, drop the entry, and
   `select` again. Never delete `state.json` for this: that also forgets every other open attempt
   and writer reservation.

A wait timeout or a question leaves the writer reserved and the wave checkpoint untouched.
A terminal `task_failed` keeps the partial changes and the same checkpoint, then goes to
correction with no cooldown.

## 6. Reviewers

`code_review` runs Standards and Spec as two independent tasks. A T3 target runs as two
`delegate_task` children with `role: "review"`, each reading the diff and reporting findings
without writing. The author of the code never reviews it, and the round limits of the skill
hold unchanged.

### The `codex-cli` runner

A target with `runner: "codex-cli"` skips the catalog and needs no cross-provider delegation,
so it also serves a coordinator in a plain terminal. Its eligibility is the preflight below, not
the T3 catalog of section 2. Check that `codex` resolves on `PATH` and
read `codex --version`. The tested minimum is codex-cli 0.179.0: an older version, or output
that does not parse as a version, makes the candidate incompatible (report it and skip it).
The review rollout is the evidence (below), and codex writes it under
`${CODEX_HOME:-~/.codex}/sessions`. A coordinator started by `ivar session start` on Linux runs
under Landlock, which does not grant that directory, and ivar does not widen the sandbox for it.
So the candidate is also incompatible unless
`test -w "${CODEX_HOME:-$HOME/.codex}/sessions"` succeeds from the coordinator's own process;
report that reason and skip it. Pass
`{"index": <i>, "provider_instance_id": "codex-cli"}` to `select`. The cooldown of `codex-cli` is
independent of the T3 `codex` instance, and it covers that instance, or one model on it, only.

Run each axis as its own process in the promoted worktree:

```bash
codex -s read-only -m <model> -c review_model=<model> [-c model_reasoning_effort=<effort>] review "<axis instructions>"
```

- Pass `review_model`: the review turn runs in a subagent that prefers `review_model` over
  `-m`, so a `review_model` in the user's `config.toml` would otherwise win. The command-line
  value beats the file. Never edit the user's `config.toml`.
- The axis prompt names the diff against each promoted repo's effective base, not the default
  branch: read `repos[].base` of `ivar feature status <feature> --json` (the field is `base` on
  each entry of `repos`, next to its `worktree`) and write `git diff <base>...HEAD` plus
  uncommitted changes. A subfeature or a feature created on another base would otherwise review
  its parent's changes.
  codex-cli 0.179.0 refuses a prompt together with `--base` or `--uncommitted`.
- The stderr header shows the parent session's model, not the review's. Do not use it as evidence.

**Evidence, before `succeeded`.** On exit 0, verify the review rollout first; a review that ran on
the wrong model or sandbox must never be recorded as `succeeded`. Read the `session id:` line from
stderr. Under `${CODEX_HOME:-~/.codex}/sessions` find the `rollout-*.jsonl` whose
`session_meta.payload.parent_thread_id` equals it and whose `source == {"subagent": "review"}`. Its `turn_context` `model`, `effort` and
`sandbox_policy.type` must equal the target's model, its effort (when set) and `read-only`. A
mismatch or a missing rollout makes the candidate incompatible: first
`ivar workflow record <attempt_token> --outcome task_failed --json` (or `cancelled`) for that
token, so no attempt stays open, then report it, add its index to `attempted` and `select` the
next one. Only a matching rollout lets you record `succeeded`.

**Failure.** On a nonzero exit call `record` with
`--terminal-json '{"source": "codex-cli", "run_id": "<id>", "exit_code": <n>, "stderr_errors": [<lines>]}'`
where `stderr_errors` holds the stderr lines that start with `ERROR:`. A refused model gives
`model_unavailable`, which cools that model only. Exit 0 with no error lines classifies as
`succeeded`, so send it only once the rollout above matched.
Each axis is its own attempt: `select` and `record` once per axis, with that process's
`session id:` as its `run_id`.
