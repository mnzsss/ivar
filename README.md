# ivar

<p align="center">
  <img src="docs/assets/ivar-fjord.png" alt="An engraved fjord with layered cliffs and dark water" width="1200">
</p>

<!-- Fjord engraving from the ivar.run social cards. -->

**One feature across repos, as one unit.** ivar brings your repositories into
one coding agent session. Review one plan, then open a pull request for each
repo you change. Works with Claude Code, OpenCode, OMP, and Codex.

```sh
curl -fsSL https://ivar.run/install | sh
```

You ask for the change in your own words. Your agent runs ivar: it opens one
feature across the repos, asks the code graph where to work and previews one pull
request per repo. You never type an ivar command after the install.

<p align="center">
  <img src="docs/assets/ivar-claude-session.gif" alt="A Claude Code session in the acme hall. You ask: add an avatarUrl field to the user profile, describe it in shared-types, return it from api, render it in web. The agent replies that the change spans three repos and runs it as one ivar feature: Bash ivar feature create avatar-url, then three shell commands that promote api, web and shared-types onto avatar-url while infra stays read-only, then the acme-ivar graph_explore MCP tool for UserProfile, which finds shared-types/user.ts used by api/src/profile.ts and web/src/profile-page.tsx. It loads the ivar-plan-feature skill, works through a todo list for the three repos, runs a Standards and a Spec review with no findings, and loads ivar-deliver-feature, whose preview shows a new pull request for api, shared-types and web and nothing for infra. You answer: ship it. The agent applies the delivery and names the three open pull requests: shared-types #1, api #1 and web #1." width="1093">
</p>

All three repos are mounted as real git worktrees on the `avatar-url` branch.
Repos you haven't promoted are guarded (kernel-enforced on Linux; see
[Limitations](docs/reference/limitations-sessions.md)).

- **Your harness:** Claude Code, OpenCode, OMP or Codex, with MCP servers declared once in `ivar.json` (`ivar mcp add figma`).
- **Plan first:** `/ivar-plan-feature` stops for your approval after requirements, analysis and plan.
- **Code graph:** one local SQLite graph of every repo. In a two-repo benchmark, discovery took a median 460k tokens instead of 738k.
- **On your disk:** single Rust binary, Apache-2.0, no account, macOS and Linux. Pull requests go through `gh`.

[ivar.run](https://ivar.run) · [Quickstart](https://ivar.run/docs/quickstart) · [Docs](https://ivar.run/docs) · [Why not just git worktree?](docs/why-not-worktree.md)

## The model

`ivar` is a local Rust CLI built around five small ideas:

1. **Hall** — a committed directory that declares the repositories a team works
   across in `ivar.json`.
2. **Feature** — one branch name shared by the repositories participating in one
   change.
3. **Promotion** — the explicit decision to make a repository writable on that
   feature. Everything else stays guarded read-only (kernel-enforced on Linux).
4. **Session** — a view directory opened for you or an agent.
5. **View Dir** — symlinks to the right real worktrees: feature worktrees for
   promoted repositories, and for the rest the feature's base (the parent's worktree, the root's base branch, or the default branch).

```text
Hall
  api ────────── promoted ──► avatar-url worktree (writable)
  web ────────── promoted ──► avatar-url worktree (writable)
  shared-types ─ promoted ──► avatar-url worktree (writable)
  infra ────────────────────► main worktree       (read-only)
                             │
                             ▼
                  Session / View Dir
         api · web · shared-types · infra · plans
```

From the view dir, one agent session describes the field in `shared-types`,
returns it from `api` and renders it in `web`. The plan, branches, and
worktrees remain on disk when the conversation ends.

## Why not just `git worktree`?

Use `git worktree` directly when one repository is the problem. `ivar` uses Git
worktrees underneath, then adds the multi-repository parts:

- one committed Hall definition that teammates can clone and `ivar sync`;
- a shared feature branch across the repositories you promote;
- read-only guards for repositories outside the feature's write scope;
- per-repository setup scripts for untracked runtime state; and
- a session view with provider configuration, plans, and durable run receipts.

Read the detailed, candid comparison: [Why not just `git worktree`?](docs/why-not-worktree.md).

## Install

```sh
curl -fsSL https://ivar.run/install | sh
```

The installer defaults to zero telemetry, and the installed `ivar` binary never
sends analytics. The update check asks GitHub for the
latest release tag at most once per 20 hours, sending only a `User-Agent`.
Set `IVAR_NO_UPDATE_CHECK=1` to turn it off. Set `IVAR_REMOTE_PREFERENCES=1` before
starting an agent to enable remote preference notices. In a hall whose
branch has an upstream, Ivar reads that branch on your git remote at most every
10 minutes per session and tells the agent when a shared preference changed.
Set `"auto_push": false` in `ivar.json` to turn off the read and automatic pushes.
Setting `"auto_commit": false` also turns off the read.

To optionally help
count successful installations:

```sh
curl -fsSL https://ivar.run/install | IVAR_INSTALL_ANALYTICS=1 sh
```

Prefer to build from source?

```sh
cargo install ivar
```

Or download a platform binary from the [latest release](https://github.com/mnzsss/ivar/releases/latest).
Each release includes `ivar-linux-x86_64`, `ivar-linux-aarch64`,
`ivar-darwin-x86_64`, and `ivar-darwin-aarch64`, plus a `.sha256` file for every
artifact. The same binaries also come compressed as `.xz` and `.gz`
(`ivar-linux-x86_64.xz` is about a quarter of the size); the install script
uses them when `xz` or `gzip` is available. Decompress with
`xz -d ivar-linux-x86_64.xz` or `gzip -d ivar-linux-x86_64.gz`, then make the
binary executable and put it on your `PATH`.

## Start with a Hall

You type two things yourself: the directory for the hall and the command that
opens your harness in it. Then you ask.

If a teammate already has a Hall, clone it and ask your agent to sync it:

```text
$ git clone <hall-url> acme && cd acme && claude

> Sync this hall.
● Bash(ivar sync)
```

If you are creating one:

```text
$ mkdir acme && cd acme && git init && claude

> Set this directory up as an ivar hall and add our api and web repos.
● Bash(ivar init --name acme)
● Bash(ivar repo add api https://github.com/acme/api)
● Bash(ivar repo add web https://github.com/acme/web)
```

Then ask for the work: the agent creates the feature, promotes the repositories
it may change, plans with `ivar-plan-feature` and stops for your approval, builds with
`ivar-execute-approved-plan` and delivers with `ivar-deliver-feature`. OpenCode, OMP and Codex work the same
way. The [getting-started guide](docs/getting-started.md) walks through both
paths.

<details>
<summary>Run it by hand</summary>

```sh
# Join a teammate's hall
git clone <hall-url> && cd <hall>
ivar sync

# Or create one
mkdir acme && cd acme
git init
ivar init --name acme
ivar repo add api https://github.com/acme/api
ivar repo add web https://github.com/acme/web

# A feature: create, promote the repos it changes, open a session
ivar feature create avatar-url
ivar feature promote avatar-url api
ivar session start avatar-url
```

</details>

## Local by architecture

**`ivar` is local-only: there is no ivar server, no account, and no analytics in
the binary.** It keeps no daemon of its own. It arranges
local directories, worktrees, and provider configuration, and keeps a local
SQLite code graph of your repositories that never leaves the machine. `ivar agent` runs the agents
you define inside Docker containers, or on the host under Landlock with
`runtime: host`, fired by systemd user timers.

The binary makes network requests in these cases, none of them to an ivar server:

- the update check described above;
- `git` and `gh`, with your own credentials, to clone repositories, open pull requests and read the hall's own branch on its remote, as described above;
- OAuth with the MCP servers your hall declares (`ivar mcp auth`), and the
  calls and token refreshes that `ivar mcp proxy` makes to each HTTP server on
  your harness's behalf;
- reading the Linear issue of a feature created with `--issue`, through the
  Linear MCP server your hall declares; a feature planned on disk never does it;
- the GitHub API, to fetch external skills;
- `git`, to exchange global skills with the connected repository in `ivar skill sync -g`;
- scheduled agents: it pulls the ivar agent images from GHCR, lets an agent
  reach the domains it lists, and POSTs to an agent's `notify` URL, or to
  `api.telegram.org` for `notify: telegram:<chat_id>`; a
  `runtime: host` agent uses the network its tool uses, unfiltered, and can
  read anything your user can, SSH keys included.

`ivar upgrade` updates `ivar` through whichever channel installed it. Read
[Concepts](docs/concepts.md) and [Limitations](docs/reference/limitations.md)
for the exact boundaries.

## Session memory

`ivar` records what happens in each session into `.ivar/memory.db`, on this machine
only: `session.started`, `session.prompted`, `session.tool` and `session.ended`, with
secrets redacted before anything reaches disk. Capture is on by default. To turn it
off, set `"memory": {"capture": false}` in `ivar.json` and run `ivar sync`.

A provider records only the events its hooks expose. OpenCode has no session end,
and T3 records its session end when a thread is closed (archived), not when a turn
finishes. The binary also records delivery events (push, pull request, rebase, integrate,
merge, cleanup, close, delete) into the same database. Session events are deleted 30 days
after the session's last observation; delivery events are kept. See the
[limitations of session capture](docs/reference/limitations-capture.md).

`ivar memory query <text>` searches the markdown pages under `docs/memory/` (`product`,
`update`, `decision`, `gotcha`, `procedure`, `concept`), with `--kind`, `--tier` and
`--tag` filters. The index follows the files on disk, committed or not, and
`ivar memory reindex` rebuilds it. See the [page format](docs/reference/on-disk-format-pages.md).
Each provider conversation also gets an uncommitted `session` page under
`.ivar/memory/session/`, written from its observations once it ends or goes idle, and
deleted 30 days later.
`ivar memory lint` checks the pages on disk against the page rules and exits non-zero on an
error.

The same server that serves the code graph serves the memory to your agent. It lists
`memory_query` and `memory_write_page` beside seventeen more memory tools, which read, patch,
delete, lint and review pages, read captured observations, and hand work between sessions.
`ivar feature deliver`
requires the review (`memory_review`) before it applies. The tools never commit. See the
[MCP memory tools](docs/reference/mcp-tools-memory.md).
Pages cite code as anchors: `memory_query` lists them, and `graph_explore` names the pages anchored to what it returns. The routine reindex re-resolves the anchors of a page when the graph no longer has one of them.

A session can leave a handoff for the next one: a summary, pending tasks, open decisions
and changed files. `ivar memory handoff` opens, lists and cancels them from a terminal. On
Claude Code, T3, OMP and Codex, `ivar memory brief` shows the open handoffs when a session starts.
Handoffs expire after `memory.handoff_ttl_days` (7 by default).

## MCP server

`ivar graph mcp` serves the hall's code graph and memory to your harness over MCP as the
`<hall>-ivar` server, with `graph_explore`, `graph_feedback` and the eighteen `memory_*` tools.
It runs inside an ivar hall; start it with `ivar graph mcp` from the hall root.

mcp-name: io.github.mnzsss/ivar

## Support

**macOS and Linux.** Windows is not supported because a view dir is built from
symlinks. WSL is untested.

Supported agent harness providers: **Claude Code**, **OpenCode**, **OMP** (Oh My Pi) and **Codex**.
The `t3` provider opens a session in T3 Code and runs Claude Code there, so it requires `claude-code`.
Codex loads a project's `.codex/` only from a git repository you have trusted, and runs a project hook only once you have trusted it, so make the hall a git repo, run `codex` in it once, and accept both prompts. Until you do, `ivar session start --provider codex` refuses to launch, because the guard would not run. Codex has no project-level slash commands and reads prompts only from `$CODEX_HOME/prompts`, which every hall shares, so ivar writes no `ivar-*` commands for it; the workflows reach Codex as skills.

## Documentation

- [Concepts](docs/concepts.md) — Hall, Feature, Promotion, Session, and View Dir.
- [Getting started](docs/getting-started.md) — join or create a Hall.
- [Day to day](docs/guides/day-to-day.md) — feature → promote → session → deliver.
- [Planning and execution](docs/guides/planning-and-execution.md) — SPDD and Run Receipts.
- [Global skills](docs/guides/global-skills.md) — keep your skills and instructions in sync across machines.
- [Command reference](docs/reference/commands.md) — the complete CLI surface.
- [Documentation index](docs/README.md) — everything else.

The hosted documentation is at <https://ivar.run>.

## Contributing

Please open an issue before a pull request — see [CONTRIBUTING.md](CONTRIBUTING.md).
Commits must be signed off under the [DCO](https://developercertificate.org/):
`git commit -s`.

## Author

Built by [Gabriel Menezes](https://mnzs.dev). Why it exists: [Building my own tool for AI agents](https://mnzs.dev/en/blog/construindo-minha-propria-ferramenta-para-agentes-de-ai/).

## License

Apache License, Version 2.0 — see [LICENSE](LICENSE) and [NOTICE](NOTICE).
The licence covers the code, not the name or the marks: see
[TRADEMARK.md](TRADEMARK.md), which lists what needs no permission.

Unless you explicitly state otherwise, any contribution you intentionally submit
for inclusion in this work shall be licensed as above, without any additional
terms or conditions.

---

<sub>single Rust binary · no runtime · no account · no ivar server</sub>
