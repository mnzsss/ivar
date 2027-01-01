---
name: ivar-configure-models
description: Choose which provider and model plans, implements and reviews features in this hall, with fallbacks. Use during hall setup or when the user asks to set, change, see or remove models per stage. Skip changing the model of the current chat and running a plan that is already configured.
---

# ivar-configure-models

Walk the user through the hall's `workflow` setting: which model runs each
stage of a feature. You propose and write; the user picks the models.

| Stage | What it routes |
| --- | --- |
| `plan` | the author who drafts the requirements, analysis and plan |
| `implementation` | the subagents who write the code |
| `code_review` | the Standards and Spec reviewers |

A stage that no file configures inherits: it runs on the model of the session
that started it. Leaving all three out is a valid choice, and the default.

## 1. Show what runs today

From the hall root:

```sh
ivar workflow resolve --json
```

When the question is about a feature whose run already started, add
`--feature <feature>`: that run may keep its own models, and the plain command
does not show them.

Tell the user, one line per stage, the ordered models and the `source`: `hall`
(`ivar.json`), `local` (`.ivar/local.json`), `override` (that run only), or
`inherit`, which has no models: say "the session's model". If they only asked to see the setting, stop here.

If the command does not exist, this `ivar` is too old for the setting. Suggest
`ivar upgrade` and stop.

Then read `version` in `ivar.json`. The setting needs 8 or later, and an older
file also refuses `ivar provider add`. When it is older, ask the user to run
`ivar migrate` in their terminal, because it asks for confirmation, and wait for
it. Never edit `version` by hand.

## 2. Find the models that can run

Offer only models you found, with the exact ID. Never write one from memory.

**In T3 Code**, call `orchestrator_capabilities`. The first answer is a short
list (`omittedModels` counts the rest): pass `search` for a model the user names
that is not in it. Match `driverKind` to the provider in ivar, and read the
effort values from that provider's option:

| `driverKind` | `provider` | Option for `reasoning_effort` |
| --- | --- | --- |
| `claudeAgent` | `claude-code` | `effort` |
| `codex` | `codex` | `reasoningEffort` |
| `opencode` | `opencode` | none: leave the effort out |

Other drivers cannot be configured here. An instance counts only when
`canRunChildTask` is true, it offers the exact model and, if the user wants an
effort, it lists that value. Offer a model when exactly one instance counts: with
two, the run cannot tell which account to use and skips it.

**Without T3 Code**, stages are not dispatched to other models: a configured
stage finds no eligible model, and the run stops to ask. Say this before going
on, and leave the stages out unless the user will run features in T3 Code. The
one exception is the local Codex reviewer below.

**The local Codex reviewer** is a `code_review` entry with `runner: "codex-cli"`.
It runs the `codex` binary, inside or outside T3 Code. Ask the user for its model
ID. Offer it only when both checks pass:

- `codex --version` is 0.179.0 or newer;
- you can create and remove a temporary file in `${CODEX_HOME:-~/.codex}/sessions`.

The run repeats these checks in its own session, which may differ from yours. On
Linux, `ivar session start` blocks that directory for Claude Code, OpenCode and
OMP, and the other reviewers need T3 Code. When the user runs features that way,
leave `code_review` out.

Last, compare the choices with `providers.available` in `ivar.json`. An entry
whose provider is not there is refused. Put `ivar provider add <provider>` in the
proposal of step 3, and run it only after the user agrees. If the session's
sandbox denies the write, ask them to run it in their own terminal, and go on
only when the provider is in the file.

## 3. Ask

Ask everything in one message, with a proposal the user can accept as is:

1. **The model for each stage**, or no choice, and an effort if they want one.
2. **A fallback for each configured stage**, optional.
3. **Who it is for:** the whole team (`ivar.json`, committed), only this user
   (`.ivar/local.json`, not committed), or a single run.

A stage takes its whole list from the first place that has one: the single run,
then `.ivar/local.json`, then `ivar.json`. Lists are never merged. Removing a
stage from one place falls back to the next one that has it. The session's model
comes back only when none of the three has the stage, so if that is what the user
wants, find every place that still sets it.

Build the proposal from what they told you (cost, quality, speed, a quota that
runs out) and these limits:

- `implementation` works with Claude Code or Codex writers, started from a
  Claude Code session. OpenCode is refused as a writer; it can plan and review.
- A Codex writer is refused until the user trusts the hall in Codex. The hall
  must be a git repo, and they run `codex` in it once and accept both prompts,
  the project and the hook. Only they can do it: put it in the proposal, and
  again in your last message. The run also refuses a Codex version that was
  not tested as a writer. Tested: codex-cli 0.179.0 and 0.180.0. Check
  `codex --version`.
- A reviewer from another provider than the writer gives a second opinion.
- A spent quota takes out every model of that provider instance. A useful
  fallback is on another provider.
- Fallback covers only a recognized provider failure, such as the Claude quota
  error. A failed test or a Codex rate limit does not switch models.

Do not write anything until the user agrees.

## 4. Write

The object has the same shape everywhere. List a stage's models in the order they
are tried, and leave out every stage the user did not choose:

```json
{
  "workflow": {
    "models": {
      "plan": [{ "provider": "claude-code", "model": "<model-id>" }],
      "implementation": [
        { "provider": "claude-code", "model": "<model-id>" },
        { "provider": "codex", "model": "<model-id>", "reasoning_effort": "high" }
      ],
      "code_review": [
        { "provider": "codex", "model": "<model-id>" },
        { "provider": "codex", "model": "<model-id>", "runner": "codex-cli" }
      ]
    }
  }
}
```

`reasoning_effort` is optional for `claude-code` and `codex`. `runner` is only for
`codex` in `code_review`. An empty list is an error: to undo a stage, remove it.

Change only the stages the user agreed to. Keep the other stages, a
`fallback_cooldown_seconds` already in `workflow`, and every other key of the
file.

- **Whole team:** edit `workflow` in `ivar.json`.
- **Only this user:** the guard refuses an agent's write to `.ivar/local.json`.
  Read the file if it exists, then give the user its full new content to save.
  A new file also needs `"version": 1`. Do not work around the guard with a
  shell command.
- **A single run:** write no file. Check the policy, the object inside
  `workflow`, with this command, which keeps nothing:

  ```sh
  ivar workflow resolve --override-json '<policy>' --json
  ```

  Then tell the user to name the models when they ask for the run. The planning
  and execution skills pass them on.
- **A run that already exists:** `--feature` replaces the whole override kept
  with the run, so read it first:

  ```sh
  ivar workflow resolve --feature <feature> --json
  ```

  Copy into the new policy each stage whose `source` is `override` and that the
  user did not change, plus `fallback_cooldown_seconds` when
  `fallback_cooldown_source` is `override`. After the user agrees, run the
  `--override-json` command above with `--feature <feature>`. The change was kept
  only if the answer has `override_run_id`. Without it, the feature has no run in
  progress and nothing was saved: tell the user.

## 5. Verify

For the team or one user, run `ivar workflow resolve --json` again. For a run,
use the answer of the `--override-json` command. Compare it with what the user
agreed to. If it is refused, the message names the entry to fix. If a stage you
wrote in `ivar.json` shows `local`, tell the user their own file overrides it.

This checks the shape and the providers. Whether a model or an effort value can
run is decided from the harness when a feature starts.

Finish with one line per stage (models in order, and the source), and say when it
applies: from the next plan or run, or only in the run they ask for. If you
changed `ivar.json`, remind the user to commit it. Do not commit it yourself
unless asked.
