# The `codex-cli` review runner

Part of [model-routing.md](model-routing.md), section 6: how a `code_review` target with
`runner: "codex-cli"` is checked, run and recorded.

A target with `runner: "codex-cli"` skips the catalog and needs no cross-provider delegation,
so it also serves a coordinator in a plain terminal. Its eligibility is the preflight below, not
the T3 catalog of section 2. Check that `codex` resolves on `PATH` and
read `codex --version`. The tested minimum is codex-cli 0.179.0: an older version, or output
that does not parse as a version, makes the candidate incompatible (report it and skip it).
The review rollout is the evidence (below), and codex writes it under
`${CODEX_HOME:-~/.codex}/sessions`. A coordinator started by `ivar session start` on Linux runs
under Landlock, which does not grant that directory, and ivar does not widen the sandbox for it.
A coordinator launched by T3 is not under Landlock, so eligibility follows the probe, not the launch mode.
`test -w` only reads permission bits, so probe for real from the coordinator's own process:
create and remove a temporary file in that directory.

```sh
dir="${CODEX_HOME:-$HOME/.codex}/sessions"
probe="$dir/.ivar-probe-$$" && : > "$probe" && rm -f "$probe"
```

When the probe fails the candidate is incompatible; report that reason and skip it. Pass
`{"index": <i>, "provider_instance_id": "codex-cli"}` to `select`. The cooldown of `codex-cli` is
independent of the T3 `codex` instance, and it covers that instance, or one model on it, only.

Run each axis as its own process in the promoted worktree:

```bash
codex -s read-only -m <model> -c review_model=<model> [-c model_reasoning_effort=<effort>] review "<axis instructions>"
```

- Pass `review_model`: the review turn runs in a subagent that prefers `review_model` over
  `-m`, so a `review_model` in the user's `config.toml` would otherwise win. The command-line
  value beats the file. Never edit the user's `config.toml`.
- The axis prompt carries the same criteria as any other reviewer's: the Standards or the Spec
  text of the skill's Phase 3 and the same `Memory refs`, so a `codex-cli` review judges what
  an inherited one would. It also asks for the graph check of Phase 3 step 1: `graph_explore`
  (the hall's ivar MCP tool), or `ivar graph explore <query>` without it, before any grep, with
  the worktree path in the tool's query, or the command run from there: otherwise the answer can
  come from the default branch. Grep alone is right only when neither answers in the read-only
  sandbox.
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
