# Recovering writer reservations

Read by the coordinator of `ivar-execute-approved-plan` at every run start, and whenever
`ivar workflow select` answers `writer_busy`. It belongs to step 4 (Reserve) of section 5 in
[model-routing.md](model-routing.md): that step creates a reservation, this file settles the ones
a dead or replaced coordinator left behind. The coordinator decides, the `ivar workflow` verbs keep
the state.

**Reconcile before you resolve, and on `writer_busy`.** The `task` of `writer` names a packet
by its stem: `01-implement.md`, `tasks/01-implement.md` and `01-implement` are one packet, and
`feature` must be the feature's name. On resume, before `resolve` and before any dispatch, run
`ivar workflow writers <feature> --json`: every row is a writer that was selected and never
reported (`task`, `run_id`, `attempt_token`, provider, model, instance, runner). Reconcile each
row first, whether or not `implementation` is still configured, so a policy removed since the
crash cannot launch a second writer for a packet whose first is still running. A `select`
that answers `writer_busy` names the same holder as `holder_attempt_token` and `holder_run_id`.
A reservation is released only with positive evidence that its writer is not running.
Reconciliation runs at every run start (a new run, a resumed run and a `--restart`ed run), whatever the resolved policy says, by the coordinator recorded on the Run Receipt.
Never reconcile while a dispatch may be in flight, and never from a second coordinator.
`--restart` interrupts the receipt, not the child process, so a restarted run reconciles too.

**Another machine.** The routing state and `workflow-writers.json` are local: they do not travel
with `ivar feature pull`. The Run Receipt records each coordinator's session and provider but not
its machine, so ivar cannot tell you where the last coordinator ran (it also records, as
`t3_thread`, the T3 thread of a coordinator that ran in one). When the run (paused or
active) came from `ivar feature pull`, or you cannot say the last coordinator ran on this
machine, `ivar workflow writers` is empty even if a writer is still running there. Ask the human
to confirm that the previous machine's writers have stopped (or stop them) before you dispatch
any writer; with no confirmation, dispatch nothing.
Reconcile in two passes. Pass 1 only records: it never calls `select`, `resolve` or `delegate_task`.
Pass 2 acts on what pass 1 collected.

**Pass 1, find each child and record it.** Find the token in `workflow-writers.json`, then look the child up by its recorded `child_thread_id` (`t3_thread_read`).
When `child_thread_id` is null, the dispatch may have died before it was saved, and the child
belongs to the coordinator that dispatched it, not to you. Search for the `attempt:<token>`
marker there first: the child threads of the previous coordinator (the session in `coordinators`
of that run's receipt, from `ivar feature execute status <feature> --run <run_id> --json`, and
the `t3_thread` of that coordinator's entry, when it has one). Then search every thread you can reach:
`t3_thread_list` with `includeSubagents: true`, `allProjects: true` and
`titleContains: "attempt:<token>"`, and `t3_thread_search` with the marker as the query (it skips
subagent threads, so it complements the list). Ask the human only when none of these finds a child.

- A child is found and still running or waiting: keep the reservation and wait for it.
- A child is found and terminal: record its real terminal evidence with
  `ivar workflow record <attempt_token> --terminal-json '{"status": ..., "run_id": "<childRunId>", "error_items": [...]}'`
  taken from its T3 activity, so a rate limit still starts its cooldown.
  Use `--outcome cancelled` only when that child was cancelled.
- No child is found and the dispatch never returned: stop and ask the human. Do not auto-cancel.
  Only when the human confirms that nothing was dispatched, run
  `ivar workflow record <attempt_token> --outcome cancelled --json`.

Write down each reconciled outcome with its packet and the row's `run_id`, then drop the entry.
A recorded provider failure is only collected here: do not `select` the next candidate yet.

**Pass 2, resolve, then act.** With every row recorded, run
`ivar workflow resolve --feature <feature> --json`, so the policy is the current one and not what it was
when the writer started, and map its `implementation` targets to candidates (section 2). Then
apply the outcome table of section 3 to each collected outcome:

- `succeeded`, the row's `run_id` is the current run's **and** the row's `plan_fingerprint` equals
  the current one (`ivar feature execute status <feature> --json`): the packet is done. Continue to
  the wave's validation; do not `select` again.
- `succeeded` in any other case: recording it releases the reservation and nothing more. The
  packet is not done, since the current plan may ask for different work under the same file name.
  Either the run was restarted or replaced (another `run_id`), or `execute accept-revision`
  changed the plan and kept the run id (another `plan_fingerprint`); the row carries the
  fingerprint it was reserved under, and an empty one means the reservation predates the field.
  When that fingerprint is empty or differs from the current one, treat the packet as not started:
  inspect what the old writer left and dispatch the current packet. When it equals the current
  one (only the run changed), run the packet's own validation against the current packet and mark
  it done only when that passes; otherwise correct or dispatch it again.
- `task_failed`: inspect the partial work and follow the skill's correction path; no fallback.
- A classified provider failure (`instance_rate_limited`, `instance_unavailable`,
  `model_unavailable`): inspect the worktree, keep what matches the packet, then `select` the
  next candidate from the policy you just resolved.
- `cancelled`, or no child ever dispatched: dispatch again only when the human confirmed it.

A `select` with a `writer` is refused with `workflow.writer_run_superseded` when its `run_id` is not
the feature's live run. That means this coordinator was replaced by a restart: dispatch nothing
and stop. It is refused with `workflow.writer_run_not_active` when the run is paused (`blocked`)
or its plan changed (`diverged`): resume the run first, then select again.
It is refused with `workflow.writer_plan_changed` when the request's `plan_fingerprint` (the one
you read from `ivar feature execute status <feature> --json`, `receipts[0].plan_fingerprint`,
when you prepared the packet) is not the run's current one: prepare the packet again under the
current plan. It is refused with `workflow.writer_rename_pending` while an interrupted
`ivar feature rename` of the feature has not finished: run it again with the same arguments. `select` refuses a
*new* request from a superseded run, but a reservation that run left stays and answers
`writer_busy` until pass 1 above reconciles it.

Never delete `state.json` for this: that also forgets every other open attempt and writer reservation.
