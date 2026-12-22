# Choosing a model for each stage

Part of the [planning and execution guide](planning-and-execution.md). By default every stage
runs on the model of the session that started it. The optional `workflow` setting picks one per
stage, and a stage you leave out keeps today's behavior:

- `plan` routes the plan author, the read-only task that drafts the requirements, analysis, plan and
  packet text. The planner still writes the files and runs every gate.
- `implementation` routes the task writers.
- `code_review` routes the Standards and Spec reviewers. It changes who reviews, not what: every
  reviewer gets the same Standards and Spec criteria, memory refs and round cap.

Each stage lists candidates in the order they are tried. The hall's `ivar.json` carries the shared
list, and `.ivar/local.json` overrides a stage for you alone. A stage takes its whole list from the
first layer that declares it: a run's `--override-json`, then `.ivar/local.json`, then `ivar.json`.

To set it up, ask your agent ("choose the models for this hall"). The `ivar-configure-models` skill
shows what runs today, offers the models your harness can run and writes the setting after you agree.
To write it by hand:

```json
{
  "version": 8,
  "workflow": {
    "fallback_cooldown_seconds": 300,
    "models": {
      "plan": [{ "provider": "claude-code", "model": "claude-opus-5-5" }],
      "implementation": [
        { "provider": "claude-code", "model": "claude-sonnet-5-5" },
        { "provider": "codex", "model": "gpt-6.2-sol", "reasoning_effort": "xhigh" }
      ],
      "code_review": [
        { "provider": "codex", "model": "gpt-6.2-sol" },
        { "provider": "codex", "model": "gpt-6.2-sol", "runner": "codex-cli" }
      ]
    }
  }
}
```

A local override that changes only the writer, in `.ivar/local.json`:

```json
{
  "workflow": {
    "models": {
      "implementation": [
        { "provider": "codex", "model": "gpt-6.2-sol", "reasoning_effort": "high" }
      ]
    }
  }
}
```

Ask the agent to apply it ("run this plan on the configured models"). At the start of planning and
of a run it reports what each stage will use:

```sh
# each stage's source (hall, local, override or inherit) and its ordered targets,
# and where the cooldown came from
ivar workflow resolve --feature <feature> --json
```

Two ways to give an override, and they differ in how long it lives:

```sh
# one-off: no --feature, so it applies to this call only and nothing is kept
ivar workflow resolve --override-json '{"models":{"implementation":[{"provider":"codex","model":"gpt-6.2-sol"}]}}' --json

# persisted for the run: --feature keeps it with the feature's active run
ivar workflow resolve --feature <feature> --override-json '{"models":{"implementation":[{"provider":"codex","model":"gpt-6.2-sol"}]}}' --json
```

A run's `--override-json` is kept with the run when you pass `--feature`: it is written next to the
Run Receipt, in `.ivar/features/<feature>/execution/workflow-override.json`, so it travels with the
receipt. Another coordinator that resumes the run and resolves with the same `--feature` gets the
override back (`source` is `override`, and `override_run_id` names the run), and the review
barrier uses that same resolved policy for both reviewers. Inside a run, always resolve with
`--feature`: without it the override is not seen. That includes the planner when it authors or
revises a plan for a feature that already has a run; only a feature without a run resolves without
`--feature`. A new run does not inherit it, and with no
active run an override applies to that one call only. The write is serialized with the run's
other transitions (start, pause, finish), so a restart's override is never replaced by the run it
replaced.
The override is kept for any run that has not ended, whether it is active, paused (`blocked`) or
`diverged`, not only an active one. The write also waits for a `feature rename`, which holds the
routing state: it is refused (`workflow.override_rename_pending`) while an interrupted rename's
marker is there, and when the feature no longer has that run under the name given
(`workflow.override_run_superseded`), so an override is never written under a name that was just
renamed away.

- **Matching configuration.** The agent reads the harness catalog and keeps a target only when
  exactly one enabled instance offers its exact model and effort. A target with none or several is
  reported and skipped, and when no target is left the agent stops and asks you instead of
  dispatching. A `codex-cli` target is not in that catalog: it is eligible when the `codex`
  binary on `PATH` is new enough and its sessions directory is writable from the agent's process
  (see below).
- **Writers.** A writer is dispatched only on a verified pair of coordinator and writer. Claude Code
  to Claude Code and Claude Code to Codex passed the smoke in T3 Code. OpenCode as a writer is
  refused: the T3 OpenCode child does not load the hall's guard, and `ivar workflow select`
  enforces it: with a `writer` it never selects an OpenCode target, reports it as excluded
  (`writer_unguarded`) and moves to the next candidate. OpenCode to Codex is not verified. OpenCode
  stays usable for the read-only roles, the plan author and the reviewers. Before a writer is
  dispatched the agent proves the guard's decision: a path in the promoted repo is allowed and a
  path outside the feature's writable set is denied. That path is a default-branch checkout of an
  unpromoted repository when there is one; when every repository is promoted it is another
  repository's default-branch checkout or a hall path the guard protects, such as `.ivar/` outside
  the feature.
- **Fallback.** Only two failures are recognized as the provider's: the Claude quota error captured
  from a T3 child (`Claude API rate limit reached. Try again later.`) and the `codex-cli` model
  refusal on stderr. For those, the attempt is recorded (`ivar workflow record`) and the next
  candidate is selected (`ivar workflow select`). Anything else, a Codex rate limit included, is a
  `task_failed`: it starts no cooldown and never falls back. Besides those two auto-classified
  failures, a harness that explicitly reports an instance-wide or a model-specific unavailability
  may be recorded by the agent as `instance_unavailable` or `model_unavailable`; these also start
  a cooldown on that scope and fall back to the next candidate.
- **Cooldown.** A failure cools one provider instance, or one model on it, never the whole
  provider: an instance-wide failure (a spent quota) skips every model of that instance, a model
  failure skips only that model. The local `codex-cli` runner and a T3 instance of the same name
  keep separate cooldowns. The cooldown is shared by every run in this hall, not by other
  halls on the machine, and lasts until the later of `now + fallback_cooldown_seconds` and the
  retry time the provider reported. When nothing is eligible, including when the only candidates
  left were already tried, `select` answers `cooling_down` with `retry_at` in Unix seconds. The run pauses, and
  asking the agent to continue after that time resumes it with an empty `attempted` list: the
  first try after a cooldown is a single probe.
- **`codex-cli` reviewers.** A `code_review` target with `runner: "codex-cli"` runs the local
  `codex -s read-only -m <model> -c review_model=<model> review "<axis>"`. The command-line
  `review_model` beats the one in your `config.toml`, and the evidence is the review subagent's
  rollout, not the header on stderr. The `codex-cli` runner has its own cooldown, independent of
  the T3 `codex` instance. It is skipped, and the agent says why, when `codex` is older than
  0.179.0 or when the agent cannot create and remove a temporary file in
  `${CODEX_HOME:-~/.codex}/sessions` from its own process. An agent started by `ivar session start`
  on Linux runs under Landlock, which does not grant that directory, and the sandbox is not
  widened for it; an agent launched by T3 is not under Landlock, so eligibility follows that probe,
  not the launch mode.
- **Writer reservations.** `select` with a `writer` reserves the packet; the agent records the
  reservation in `workflow-writers.json` before dispatching. If an agent stops between the two,
  `select` answers `writer_busy` with the holder's `holder_attempt_token` and `holder_run_id`.
  A packet is one reservation however it is spelled (`01-implement.md`, `tasks/01-implement.md`
  and `01-implement`), and `ivar workflow writers <feature> --json` lists the reservations a
  feature still holds. The agent reconciles each one at every run start, a new run, a resumed run
  and a run restarted with `--restart`, before it resolves the policy and before any dispatch, so a
  writer left running is never joined by a second one, even after the `implementation` setting was
  removed; a restart interrupts the receipt, not the child process. Reconciliation is two passes:
  the agent first records every writer's outcome, without selecting or dispatching anything, then
  resolves the current policy, and only then acts: a `succeeded` writer of the current run
  continues, a `task_failed` goes to correction, a provider failure falls back to the next
  candidate of the policy it just resolved.
  The coordinator pins the plan: the `writer` of a `select` request is
  `{feature, task, run_id, plan_fingerprint}`, with the run id and fingerprint read from
  `ivar feature execute status <feature> --json` when the packet was prepared. `select` stores that
  fingerprint only when it is still the live run's, and refuses with `workflow.writer_plan_changed`
  otherwise, so a packet prepared before `execute accept-revision` is never reserved under the
  revised plan. `ivar workflow writers` shows the stored value as `plan_fingerprint` (empty for a
  reservation that predates the field). A `succeeded` writer completes its packet only when its run is the current run and that
  fingerprint is the current one. `execute accept-revision` changes the fingerprint and keeps the
  run id, so a packet may change under a writer that is still running; a restart changes the run
  id. In both cases the writer's reservation is released but the packet is not done, because the
  plan may now ask for different work under the same file name. The agent dispatches the current
  packet when the reserved fingerprint is empty or differs from the current one, and when only the
  run changed it re-runs the packet's validation and accepts the packet only if that passes.
  Every writer dispatch carries `attempt:<attempt_token>` on the first line of its task text, and
  only the coordinator on the Run Receipt reconciles. It finds the child by the recorded
  thread id, or by that marker; when the id was never saved, the child belongs to the previous
  coordinator, so the agent searches that coordinator's child threads and then every thread it
  can reach for the marker. A child still running keeps the reservation; a terminal child is
  recorded with its real outcome, so a recognized quota error still cools down; with no child found, the agent
  asks you before cancelling anything.
  A coordinator whose run was restarted cannot reserve a writer any more: `select` refuses a
  writer whose run is not the feature's live run (`workflow.writer_run_superseded`), so two
  coordinators never dispatch the same packet. That is a refusal of a *new* request: a reservation
  the superseded run left is not released by it. It stays, and a `select` for that packet answers
  `writer_busy` until the agent reconciles it.
  Only an `active` run takes a new writer reservation. A run that is paused (`blocked`) or whose
  plan changed (`diverged`) still owns the feature, but no coordinator is dispatching for it, so
  `select` refuses with `workflow.writer_run_not_active`; resume the run first. The run is read
  again once the routing state is held, so a feature renamed or replaced in the meantime is
  refused too (`workflow.writer_run_superseded`) rather than reserved under a name no run answers
  to. No writer is reserved either while an `ivar feature rename` of the feature was interrupted
  (`workflow.writer_rename_pending`): its marker leaves both names pointing at one directory, so run
  the rename again to finish it, and select afterwards. Resolving the policy for an override is not
  limited to an active run.
- **Resuming on another machine.** The routing state and `workflow-writers.json` stay on the
  machine that wrote them, so after `ivar feature pull` brings a paused or active run,
  `ivar workflow writers` is empty even when a writer is still running on the old machine. The Run
  Receipt does not record which machine a coordinator ran on, so the agent cannot compare: it asks
  you to confirm that the previous machine's writers have stopped, and dispatches no writer
  until you do.
- **Renaming a feature.** Reservations are keyed by the feature's name, so `ivar feature rename
  --name` is refused (`rename.blocked`, scope `workflow`) while the feature holds open writer
  reservations; the error names the tasks. The rename holds the routing state while it checks and
  while it changes the name, so a `select` that arrives meanwhile waits for it. A rename retried after
  a crash (its marker is still there) checks the reservations again before it goes on. Reconcile them first (`ivar workflow writers <feature>`,
  then `ivar workflow record <attempt_token>` for each writer that has stopped) and run the rename
  again. Changing only the branch is not affected.
- **Deleting a feature.** A reservation outlives the feature's directory, so `ivar feature delete`
  and `ivar feature cleanup` (its apply step) are refused (`feature.open_writers`) while the
  feature, or a subfeature they would remove, holds an open writer reservation; nothing is removed.
  Reconcile as for a rename (`ivar workflow writers <feature>`, then `ivar workflow record
  <attempt_token>` for each writer that has stopped) and run the command again. Both hold the
  routing state while they check and tear down, so a `select` that arrives meanwhile waits.

The routing state is `.ivar/workflow/state.json`: local to this hall on this machine, outside
feature snapshots. Deleting it also drops open attempts and writer reservations, so confirm that no
writer child is live first.
