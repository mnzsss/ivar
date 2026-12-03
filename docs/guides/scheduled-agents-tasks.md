# Scheduled agents: Agent Tasks

Part of [Scheduled agents](scheduled-agents.md).

## Agent Tasks

An Agent Task is an agent file with `at:` instead of `schedule:`. It runs once,
from its timer, at an absolute time, and then moves to `agents/done/`. Use it
for a deferred check: "look at this again in two days". It is unrelated to the
tasks in a feature plan.

`agents/recheck-prices.md`:

    ---
    at: 2026-11-08T09:00
    tool: claude
    network: [api.anthropic.com]
    notify: telegram:-1001234567890
    ---
    Check whether the vendor changed the price of the Pro plan. Report only the change.

`at` is an ISO 8601 date and time with minute precision, with no seconds:

- `2026-11-08T09:00` is local time on the machine that runs the timer.
- `2026-11-08T09:00-03:00` (or `…Z`) carries its own offset, so it names the same
  instant everywhere.
- Relative values such as `2d` are refused: work out the date and write it.

Every other field works as in a recurring agent (`access`, `runtime`, `network`,
`secrets`, `notify`, `timeout`, `workdir`). `schedule` and `catchup` cannot be
combined with `at`.

### What `ivar agent sync` does

- It writes a one-shot systemd timer with `OnCalendar=` set to the resolved time and
  `Persistent=true` always, so a machine that was off or asleep at that time runs the
  task when it comes back; this is the recovery after downtime, and needs no `catchup`.
- It ignores `agents/done/` as a source of agents.
- It removes the timer and service of every concluded task, which is how a finished
  task's unit goes away.
- When `at` is already in the past, it starts the task right away as a timer run and
  says so (`fired now`). It does the same for a task that is still pending after its
  timer elapsed, for example one that ended `skipped`. A time that falls in a clock
  change and that `date` cannot place is not fired by guesswork; fix the `at`.

### Rehearsal versus timer run

Only a run fired by the timer concludes a task, whatever its outcome except `skipped`:
`succeeded`, `failed`, `blocked` and `timed_out` all conclude it. A `skipped` run (the
previous run was still going) never ran, so the task stays pending.

`ivar agent run <name>` is a rehearsal. It runs the same path, writes a receipt and
notifies, but the task stays pending and its timer is untouched. A rehearsal's receipt
carries `trigger: manual`.

There is no automatic retry. A task that `failed` is concluded; copy it back from
`agents/done/` to `agents/` with a new `at` to run it again.

### Conclusion

When a timer run concludes a task:

- The file moves to `agents/done/<name>.<at as YYYY-MM-DDTHHMM>.md`, for example
  `agents/done/recheck-prices.2026-11-08T0900.md`. If that name exists, the run id is
  appended (`<name>.<at>.<run-id>.md`). An existing file is never overwritten. The time
  in the name is the `at` as written, with no offset.
- The receipt and the `notify` message show the scheduled time and the real one
  (`scheduled 2026-11-08T09:00 · ran 2026-11-08T12:00:03…Z`). The receipt keeps the
  scheduled time in `scheduled_at`, and a webhook summary carries it too.
- An `agent_task.concluded` observation goes through the memory spool, like the
  delivery events, and reaches `memory.db` on the next drain. Its body holds the task
  `name`, `at`, `ran_at`, `outcome`, `run_id` and the `output_tail`. It is a plain
  event with no prompt origin, so no session treats it as something the user said.
- If the file cannot be moved, the receipt is still written and the command warns with
  `agent.task_not_concluded`; the task stays pending and no observation is recorded.

`ivar agent status` lists each pending task with its time and the resolved
`OnCalendar` value. Concluded tasks are not listed.

The `NOW` column shows `running since <time>` while a run of the agent is going, from
the timer, `ivar agent run` in the background or `--wait`, and `-` otherwise. With
`--json`, each agent has `run`: `{"state": "idle"}`, or `{"state": "running", "run_id",
"trigger", "started_at"}`. A run records itself in `.ivar/agents/current/<name>.json`
while it holds the agent's lock. Status reads that file and checks that its process is
still alive, so a run that died does not show as running, and the query never touches
the lock.
