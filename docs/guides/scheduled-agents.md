# Scheduled agents

An agent is one Markdown file in `agents/` at the hall root. Its frontmatter
says when and how it runs; its body is the prompt. systemd fires each run;
ivar runs no process of its own between runs. Linux with systemd only.

## An agent file

`agents/triage.md`:

    ---
    schedule: "0 7 * * 1-5"
    tool: claude
    model: sonnet
    network: [api.anthropic.com]
    secrets: [ANTHROPIC_API_KEY]
    notify: https://hooks.example.com/ivar
    timeout: 20m
    workdir: app
    ---
    Read the open issues in app and write a triage summary.

## Fields

| Field | Default | Rule |
| --- | --- | --- |
| `schedule` | required, unless `at` is set | 5-field cron, or `@hourly`, `@daily`, `@weekly`, `@monthly`, `@yearly`; refused when day-of-month and day-of-week are both set |
| `at` | — | makes the file an [Agent Task](#agent-tasks): one run at an absolute time. Replaces `schedule` (refused together) and refuses `catchup` |
| `tool` | — | `codex`, `claude` or `opencode`; required unless `image` is set |
| `model` | tool default | passed to the tool unchanged |
| `image` + `command` | — | run your own image and argv instead of `tool` |
| `access` | `read` | `read`: repos mounted read-only, the run produces a report. `feature`: only the `agent-<name>` feature worktree is writable |
| `sync_hall` | `true` | `false` requires `access: read` and skips the runner's automatic Git synchronization. An omitted or `null` value uses the default |
| `runtime` | `docker` | `docker`: the container below. `host`: the installed `tool` under your own login, confined by Landlock; needs `tool`, refuses `image`, `command` and `network` |
| `workdir` | `/workspace` | relative path under the hall's repos, first segment is the repo; required for `access: feature` |
| `write` | `[]` | `runtime: host` only. Extra writable paths: absolute (`/srv/out`), home-relative (`~/.cache/x`) or hall-relative (`brand/metricas`); no `..`. Each must exist when the run starts |
| `env` | `{}` | `runtime: host` only. Literal variables for the tool's process, such as `{TMPDIR: /tmp, XDG_CURRENT_DESKTOP: KDE}` (with `/tmp` also in `write`: the run writes only its scratch, its state directory, `.ivar/secrets/mcp-tokens/`, the feature worktree with `access: feature` and the `write` paths; a `TMPDIR`, `TMP` or `TEMP` pointing elsewhere makes `mktemp` and `os.tmpdir()` fail with `Permission denied`). Names match `^[A-Z_][A-Z0-9_]*$`; `PATH`, `HOME`, any `GIT_*`, the state variables of every tool (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME`) whatever `tool` is set, `OPENCODE_CONFIG_CONTENT` and names in `secrets` are refused. Values stay in the agent file as written and are not redacted: never put a secret here |
| `network` | `[]` | bare hostnames the egress proxy allows; everything else fails |
| `secrets` | `[]` | names (`^[A-Z][A-Z0-9_]*$`) read from `.ivar/secrets/agents.env` |
| `notify` | — | `http(s)://` URL that receives a JSON run summary, or `telegram:<chat_id>` to message a Telegram chat (see [Telegram](#telegram)) |
| `scripts` | `[]` | hall scripts the agent calls, as hall-relative paths under `.ivar/scripts/` or `.ivar/scripts-local/` (`.ivar/scripts/deploy-staging.sh`). Each must exist, and each must be approved before the run launches; see [Scripts](#scripts) |
| `timeout` | `30m` | `90s`, `45m`, `2h`; at most `24h` |
| `catchup` | `false` | recurring agents only. `true`: when the machine was off or asleep at the scheduled time, run once as soon as the timer is active again, however many runs were missed. Sets `Persistent=true` on the timer and `ivar agent sync` gives it the systemd stamp that catch-up needs (see [Catch-up stamp](#catch-up-stamp)); run `ivar agent sync` after changing it |

## Agent Tasks

An Agent Task is an agent file with `at:` instead of `schedule:`: one run at an
absolute time. See [Scheduled agents: Agent Tasks](scheduled-agents-tasks.md).

## Commands

| Command | Does |
| --- | --- |
| `ivar agent sync` | installs, updates and removes the systemd user timers for `agents/*.md` |
| `ivar agent status` | schedule (or the pending `at` of a task), next run, last outcome, whether a run is going now (`running` and since when, or `-`) and timer state per agent |
| `ivar agent run <name>` | runs now, through the same path the timer uses, in the background: the command returns at once and `ivar agent logs <name>` prints the run once it ends; `--wait` stays attached and prints the receipt. For an Agent Task it is a rehearsal and the task stays pending |
| `ivar agent resume [<name>]` | runs again every agent whose latest run is `blocked`, or only `<name>`'s, and prints how each ended; see [Blocked runs](#blocked-runs) |
| `ivar agent logs <name> [--run <id>]` | output of the latest or given run; also reads a concluded Agent Task after its file moved to `agents/done/`, as long as its receipts are still on this machine |
| `ivar agent feedback <run-id> --rating up [--comment <text>]` | records your verdict on the run; `--rating` is `up` or `down` |
| `ivar agent notify telegram setup` | asks for the bot token, finds the chat, sends a test message and sets `notify` on the agents you pick |

Every command takes `--json`.

## Creating and removing agents with the skill

The shipped `ivar-schedule-agent` skill writes and removes agent files for you, and
writes nothing before you agree.

- **Create.** It suggests an agent only from something you state in the current
  turn: a deferred check ("look at the vendor price again in two days"), which
  becomes an Agent Task, or a declared rhythm ("every morning", "weekly"), which
  becomes a recurring agent. It proposes a block with the name, when (with the
  time zone, and `at:` in ISO 8601 for a task), what it does, `tool`, `runtime`
  and `access`, each script in `scripts:` with its approval state from
  `ivar script check`, and `notify`. You accept with corrections or decline; a
  decline or no answer records nothing. It asks before `ivar agent sync` and
  before `ivar agent run`, and for a task it tells you the file moves to
  `agents/done/` when its timer run concludes and that a manual run is only a
  rehearsal. An unreviewed script blocks the run until you approve it with
  `ivar script approve` in an interactive session.
- **Remove.** For any agent, a pending Agent Task included, it confirms with you,
  deletes the file in `agents/`, asks before `ivar agent sync` (which removes the
  timer), and tells you to commit the removal. If an `accepted` automation
  decision (`ivar automation decisions`) has the file as its artifact, it runs
  `ivar automation undo` with its id so the request can be proposed again.

An agent created this way records no automation decision. Repetition across
sessions is the `ivar-review-automations` skill's job, which links an existing agent to a
repeated request.

## Telegram

`notify: telegram:<chat_id>` sends each run's outcome and the last 2000
characters of its output to a Telegram chat, fewer when the message would
pass Telegram's 4096-unit limit. For `tool: claude` the output is Claude's
final message only, so progress text written mid-run never reaches it. `<chat_id>` is a number
(`123456`, `-1001234567890` for a group) or a public channel's
`@username`; to post in a channel, the bot must be one of its admins.

Create a bot with @BotFather, then run `ivar agent notify telegram setup`.
It asks for the token without echoing it, checks it with Telegram, saves
it in `.ivar/secrets/agents.env` as `TELEGRAM_BOT_TOKEN`, lists the chats
that have messaged the bot, sends a test message, and offers to set
`notify` on your agents; an agent file it cannot update is left as it
was and listed with the reason. It needs a terminal; without one, put the token
in `agents.env` yourself and write the `notify` line by hand.

ivar reads the token when the run ends; the agent does not see it unless
it lists it in `secrets`. A failed send is recorded in the receipt's
`notify_error`, with the token replaced by `[redacted]`, and never changes
the run's outcome. Changing `notify` needs no `ivar agent sync`.

## Scripts

An agent that calls hall scripts (see `ivar script list`) lists them in `scripts:`:

    ---
    schedule: "0 7 * * 1-5"
    tool: claude
    secrets: [STAGING_TOKEN]
    scripts: [.ivar/scripts/deploy-staging.sh]
    ---
    Deploy the latest build to staging and report the result.

Each entry is a hall-relative path to a file under `.ivar/scripts/` or
`.ivar/scripts-local/`, with no `..`, `.` or empty segment and no leading `/`.
A path that is not one, or a file that does not exist, makes the agent file
invalid when it loads (`agent.invalid`, naming `scripts`), like any other bad
field.

A script gets the environment of the agent that calls it: its `runtime`, its
`write` paths, its `env` and its `secrets`. A script that reads a variable its
header declares in `# env:` needs that variable in `secrets` or `env`;
`ivar agent sync` warns `agent.script_env_missing` for one that is in neither.

### The pre-launch check

Before it launches anything, a run compares the sha256 of each listed script
with the approval `ivar script approve` recorded for that path. The run is
refused when any script was never approved or has changed since:

- the tool or image is not launched;
- the receipt is `failed`, and its output starts with `agent.script_unreviewed:`
  and names each unreviewed path with why (`no approval`, `changed since
  approval`, or `missing`);
- `notify` sends that outcome and output like any other `failed` run.

An agent with every listed script approved launches as usual. The check reads
`memory.db` and never writes to it. Only a human approves a script, so the
agent cannot clear the block itself.

### Fixing `agent.script_unreviewed`

Read the script, then approve it in an interactive session:

    ivar script approve .ivar/scripts/deploy-staging.sh

The next run proceeds, whether the timer fires it or you run `ivar agent run
<name>`. Editing a script invalidates its approval, so approve it again after
every change.

## Blocked runs

A `runtime: host` run first checks that its `tool` is installed, answering and logged
in; if not, it does not start and the receipt is `blocked`. `ivar agent resume [<name>]`
runs blocked agents again once you fixed the cause, and `agents.problem_notify` in
`ivar.json` tells a webhook or Telegram chat whenever a run ends `blocked`. See
[Scheduled agents: blocked runs](scheduled-agents-recovery.md).

## What a run can reach

The container runs as uid 1000 with every capability dropped, no Docker
socket, no home directory and no git credentials. Its only network is an
internal Docker network whose one exit is a tinyproxy that allows the
domains in `network`. To reach a gateway on the host, list
`host.docker.internal`.

## Runtime: host

`runtime: host` runs the `codex`, `claude` or `opencode` installed on your machine,
with your interactive login. [Host runtime](scheduled-agents-host-runtime.md) covers
what it can write, the environment it gets and how it differs from `runtime: docker`.

## Outcomes

`succeeded`, `failed`, `blocked` (the tool asked for input, and the run is
stopped at once; the run declared it, see below; the provider check failed; or
`ivar` refused a precondition before launching, such as a secrets file that is not
owner-only; `ivar agent resume` runs it again), `skipped` (the previous
run was still going), `timed_out`. Receipts live in
`.ivar/agents/runs/<agent>/<run-id>.json`. For an Agent Task, only a
`succeeded` run concludes it; see
[Agent Tasks](#agent-tasks).

By default, before the repos are mounted, the runner fetches and fast-forwards each repo's
default branch, as `ivar session start` does, so the agent reads what the
origins have and not what the last sync left. It is best effort: a repo whose
fetch fails or whose default branch cannot fast-forward is read as it is on
disk, and the receipt names it in `fetch_warnings`
(`agent.smart_fetch_failed` or `agent.smart_fetch_skipped`). The outcome does
not change. Every fetch into a repo's bare clone (Smart Fetch, `feature promote`,
session base views) runs under one per-repo lock, so simultaneous runs fetch
one at a time and none of them fails on git's ref lock. The wait has no
timeout: a fetch stuck on the network holds the others.

Set `sync_hall: false` in a read agent's frontmatter to use the local default
branches as they are. The runner skips Smart Fetch before launch and skips
automatic hall commits and pushes after success. Timer and manual runs still
write their usual receipts and send configured notifications. A successful
Agent Task still moves to `agents/done/` locally.

### Declaring an outcome

A run with `tool:` can report that it could not do its work. If the last
non-empty line of its output starts with `BLOCKED:` the receipt records
`blocked`; if it starts with `FAILED:` it records `failed`. The receipt's
`exit_code` stays what the tool returned. `ivar agent status`, `ivar agent
logs` and the notification show the declared outcome.

- The match is case-sensitive: `blocked:` does not count. Markdown wrappers
  at the start of the line are ignored, so `` `FAILED: x` ``, `**FAILED:** x`,
  `__FAILED:__ x`, `**FAILED**: x`, `> BLOCKED: x` and `- FAILED: x` all
  count. Only the start of the last non-empty line counts, so a sentinel
  earlier in the output, in the middle of a line (`done BLOCKED: x`), or
  echoed back from the prompt, changes nothing.
- A timeout or a pending approval still wins over a declaration. A
  declaration wins over the exit code, so `BLOCKED:` with exit 1 is `blocked`.
- It does not stop the run; it is read after the process ends.
- Runs with `image:` and `command:` are not prompt-driven and ignore it.
- A prompt whose output happens to end in `BLOCKED:` or `FAILED:` is
  now recorded accordingly, including when the marker is wrapped in markdown
  (earlier versions required plain text); add a closing line if that is not
  what you want.

Tell the agent in its prompt to finish with `BLOCKED: <reason>` or
`FAILED: <reason>` when it cannot do the work.

## `access: feature`

The run writes into feature `agent-<name>`. ivar commits on the host after
the container exits and records a `deliver` preview fingerprint in the
receipt. Nothing is pushed: run `ivar feature deliver agent-<name>
--fingerprint <fp>` yourself to open the PR.

Pushing is meant to happen on the host, through `deliver`. Do not give a
feature agent a git host in `network` together with a token in `secrets`:
that pair lets it push from inside the container.

## Secrets

`.ivar/secrets/agents.env` holds `NAME=value` lines and must be mode 600.
Only the names an agent lists are passed in, and their values are removed
from receipts, logs and notifications.

## Catch-up stamp

`Persistent=true` only works from a stamp file systemd keeps for the timer,
`$XDG_DATA_HOME/systemd/timers/stamp-<timer>` (`~/.local/share/...` by
default), whose mtime is the last time the timer fired. A timer that never
fired, or whose stamp was lost, has no last run to count from, so a run missed
while the machine was off is never caught up, and nothing else shows it.

`ivar agent sync` writes the stamp of every `catchup: true` timer that lacks
one, dated at the last occurrence of its schedule, so the next boot catches up
what was missed after that and the sync itself runs nothing. A stamp that
exists is left as it is. When a running timer gains a stamp this way, `sync`
restarts that timer so systemd reads it. It skips a timer whose last occurrence
it cannot place, such as a local time a clock change skipped.

Because the stamp starts at the last scheduled time, the run of that occurrence
is not caught up if it was already missed when `sync` wrote the stamp: with a
`0 7 * * *` agent, a `sync` at 09:30 on a stampless timer does not run the 07:00
one.

`ivar agent status` shows `stale catchup` in the SYNC column for an installed
`catchup` timer with no stamp (`"state": "stale_catchup"` in JSON), and
`ivar doctor` reports `agent.catchup_stamp_missing` on Linux for the same case,
with `ivar agent sync` as the fix. Agent Tasks and agents without `catchup` are
not checked.

## Requirements

When the hall has agent files, `ivar doctor` reports
`agent.unsupported_platform` on macOS and other non-Linux systems. Agent
timers need Linux with systemd; installing Docker alone does not provide
them. No Linux requirement probes run on those systems, and a hall with no
agent files gets no agent platform finding.

On Linux, `ivar doctor` reports each missing piece and its fix: a systemd user
instance, linger (`loginctl enable-linger $USER`), the Docker client, a
reachable daemon, and a warning when Docker runs as root.

For `runtime: host` agents it checks instead that the tool is on `PATH`
(`agent.tool_missing`) and that the kernel has Landlock
(`agent.landlock_unavailable`); without Landlock a host run is refused
and its receipt is `blocked`. Docker is not checked when no agent uses it.

Each service pins the `PATH` that `ivar agent sync` ran with, because a
`catchup` run fires as soon as the systemd user manager starts, before your
login session has exported its own `PATH`. That early, the network may be
down too, so a timer run of `claude` or `codex` first waits up to two minutes
for the tool's API host to resolve; after that it starts anyway and records
whatever the tool reports. Host agents of the same tool then run one at a
time, so several `catchup` runs at boot do not race on the tool's single-use
refresh token (see [host runtime](scheduled-agents-host-runtime.md)). Run `ivar agent sync` again after
installing the tool somewhere new. Run it with the installed `ivar` too: the
service runs the binary that synced it, and one under a cargo `target/`
directory warns `agent.ivar_bin_in_build_dir`, since a rebuild or
`cargo clean` changes or removes it.

An agent file that fails to load when its timer fires writes no receipt;
its error is only in the systemd journal: `journalctl --user -u <unit>`. An
Agent Task in that state stays pending, and its timer has already elapsed:
fix the file and run `ivar agent sync`, which fires it.

## Weekly memory curation

Ask the `ivar-meditate-memory` skill to install its weekly Meditate template
when the hall owner requests scheduled curation. The template uses a host
agent with read access and `sync_hall: false`. Setup binds the hall, installed
helper and chosen provider in the prompt and inlines the curation reference
for scratch runs.

Manual and timer runs use the same agent lock. Complete reports live in
`.ivar/agents/state/meditate-memory/<tool>/meditate-memory/<snapshot_id>.md`
in the hall. The helper reuses reports across provider changes and skips
snapshots whose events all appeared in earlier reports. Keep the template's `IVAR_MEDITATE_RECEIPT: status`
environment setting. It makes the host runner save only a generic status from
`$IVAR_MEDITATE_STATUS_FILE` in the receipt. A missing or invalid status fails
the run without copying the tool transcript into the receipt.

Open a report interactively to review individual recommendations. The
snapshot, scope and target identify each draft and verdict through
`memory_learning_review`. Agent feedback covers the whole run. Applying a
recommendation requires explicit user approval and revalidation of the
destination.
