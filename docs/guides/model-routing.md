# Choosing a model for each stage

Part of the [planning and execution guide](planning-and-execution.md). By default every stage
runs on the model of the session that started it. The optional `workflow` setting picks one per
stage, and a stage you leave out keeps today's behavior:

- `plan` routes the plan author, the read-only task that drafts the requirements, analysis, plan and
  packet text. The planner still writes the files and runs every gate.
- `implementation` routes the task writers.
- `code_review` routes the Standards and Spec reviewers.

Each stage lists candidates in the order they are tried. The hall's `ivar.json` carries the shared
list, and `.ivar/local.json` overrides a stage for you alone. A stage takes its whole list from the
first layer that declares it: a run's `--override-json`, then `.ivar/local.json`, then `ivar.json`.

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
ivar workflow resolve --json
```

- **Matching configuration.** The agent reads the harness catalog and keeps a target only when
  exactly one enabled instance offers its exact model and effort. A target with none or several is
  reported and skipped, and when no target is left the agent stops and asks you instead of
  dispatching.
- **Writers.** A writer is dispatched only on a verified pair of coordinator and writer. Claude Code
  to Claude Code and Claude Code to Codex passed the smoke in T3 Code. OpenCode as a writer is
  refused: the T3 OpenCode child does not load the hall's guard, and `ivar workflow select`
  enforces it: with a `writer` it never selects an OpenCode target, reports it as excluded
  (`writer_unguarded`) and moves to the next candidate. OpenCode to Codex is not verified. OpenCode
  stays usable for the read-only roles, the plan author and the reviewers.
- **Fallback.** When a child ends with a rate limit, an unavailable instance or an unavailable
  model, the attempt is recorded (`ivar workflow record`) and the next candidate is selected
  (`ivar workflow select`). A task that fails on its own merits never falls back and starts no
  cooldown.
- **Cooldown.** A failed instance or model is skipped by every run on this machine until the later
  of `now + fallback_cooldown_seconds` and the retry time the provider reported. When nothing is
  eligible, `select` answers `cooling_down` with `retry_at` in Unix seconds. The run pauses, and
  asking the agent to continue after that time resumes it: the first try after a cooldown is a
  single probe.
- **`codex-cli` reviewers.** A `code_review` target with `runner: "codex-cli"` runs the local
  `codex -s read-only -m <model> -c review_model=<model> review "<axis>"`. The command-line
  `review_model` beats the one in your `config.toml`, and the evidence is the review subagent's
  rollout, not the header on stderr.

The cooldown state is `.ivar/workflow/state.json`: local to the machine, outside feature snapshots.
