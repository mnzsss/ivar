# Getting started

## First, what you are getting into

A **hall** is a directory that owns several git repos. The file that defines it,
`ivar.json`, is committed to the hall's own git history — so a hall is something
one person sets up and everyone else clones.

That means there are two ways you arrive here, and they are genuinely different
tasks. Pick the one that describes you:

- **[Someone gave me a hall](#joining-a-hall)** — a repo URL, or a directory that
  already has an `ivar.json`. This is the common case.
- **[I am creating the hall](#creating-a-hall)** — you are the first one in.

If you have not read [Concepts](concepts.md), read it first. It is five terms and
takes about three minutes, and both paths below assume them.

## Before either path: install

```sh
curl -fsSL https://ivar.run/install | sh
```

The script detects your platform, verifies the download's SHA-256 before making
it executable, and installs into `$IVAR_INSTALL_DIR`, defaulting to
`~/.local/bin`. It then runs what it installed and prints the version it reports,
so the last line is a fact about the file on your disk rather than about the
release it asked for. If your shell resolves a different `ivar` — an older
build earlier in `PATH` — the script says so and names the file that wins.

By default, the installer sends zero telemetry and makes no network requests
beyond downloading the release binary and its checksum. The installed `ivar`
binary never sends analytics. It checks for a newer
release at most once per 20 hours and says so in one line on stderr — run
`ivar upgrade` to take it, or set `IVAR_NO_UPDATE_CHECK=1` to stop checking. If you want to help count
successful installations, you can explicitly opt in:

```sh
curl -fsSL https://ivar.run/install | IVAR_INSTALL_ANALYTICS=1 sh
```

This sends a single anonymous install success event after the binary has been
verified and placed.
On Arch, `yay -S ivar-bin` installs the same prebuilt binary through pacman, and
`yay -S ivar` builds it from the release tag.

Or `cargo install ivar` if you have a Rust toolchain and would rather build from
source. Or take the binary for your platform from a
[release](https://github.com/mnzsss/ivar/releases/latest), `chmod +x` it, and put
it on your `PATH` yourself — every release page lists the SHA-256 of each asset.

```sh
ivar --version
```

**macOS and Linux.** Windows is not supported: the view dir is built entirely
from symlinks, which need Developer Mode or admin rights there. WSL is untested.

## Before either path: authenticate

`ivar` clones repos and opens pull requests as you. It never stores a GitHub
credential of its own; it uses what you already have, in this order:

1. **`gh`**, if it is installed and logged in. `gh auth status` should say so.
2. **`GITHUB_TOKEN`** or **`GH_TOKEN`** in the environment.
3. Otherwise it stops and says so.

There is no anonymous fallback. A private repo failing to clone with an
unhelpful error, twenty minutes into a setup, is worse than being told up front.

```sh
gh auth login      # or: export GITHUB_TOKEN=...
```

## Joining a hall

You have been given a hall's git URL. Clone it and let `ivar` build the rest:

```sh
git clone <hall-url> && cd <hall>
ivar sync
```

`ivar sync` reads the committed `ivar.json` and makes your machine match it:
clones every repo bare, cuts a default-branch worktree for each, materialises
the config for the harnesses the hall uses — including the `/ivar-*` workflow
commands each provider gets — and runs each repo's setup script so a fresh
worktree has its `.env` and its `node_modules`.

That is the onboarding claim, and it is the whole of it — one command, N repos.

Check what you got:

```sh
ivar status
```

Now start working. Either pick up a feature that already exists:

```sh
ivar feature list
ivar session start <feature>
```

…or make one, which is the [day-to-day loop](guides/day-to-day.md).

**`ivar sync` is safe to re-run.** It is idempotent by design: run it whenever
you pull the hall and someone has added a repo. It never touches a git remote —
refreshing branches is `ivar repo pull`, deliberately a separate verb.

## Creating a hall

You are setting up the directory the rest of the team will clone.

```sh
mkdir acme && cd acme
ivar init --name acme --origin git@github.com:acme/hall.git
```

`--origin <url>` also runs `git init -b main` (unless the directory is already
inside a git repository) and adds the `origin` remote, so `ivar repo create
--local` works right away — it needs the hall's `origin` to push to. Use `--git`
alone to create the repository with no remote yet. Both are safe to repeat: an
existing repository is never reinitialised, an `origin` with the same URL is
left alone, and one with a different URL is refused rather than overwritten.
Without either flag, `ivar init` does not touch git, and you can run `git init`
yourself first as before.

That writes three things: `ivar.json` (committed — the hall's identity), `.ivar/`
(local, gitignored — clones, worktrees, state), and the `.gitignore` lines that
keep the second out of the first. It also creates the hall's canonical
instructions (`HALL.md`, committed) and the selected provider's root alias — a
relative symlink (`CLAUDE.md` for Claude Code, `AGENTS.md` for OpenCode, OMP and Codex) — and
installs the selected provider's `/ivar-*` workflow commands into its native
command directory. Adding a provider later with `ivar provider add` creates
that provider's alias and installs its commands in the same run; `ivar sync`
repairs the whole topology. See [Codex project trust](guides/codex.md) when
using Codex directly or through T3.

Add the repos the team's work spans:

```sh
ivar repo add api  https://github.com/acme/api
ivar repo add web  https://github.com/acme/web
ivar repo add docs https://github.com/acme/docs
```

Each one is declared in `ivar.json`, cloned bare, and given a default-branch
worktree — and its output invites you to run `/ivar-relations <repo>` to record
how it belongs with the other repos in the hall.

If a repo needs bootstrapping that git does not carry — a worktree shares history
but not untracked files, so it has no `.env` and no `node_modules` — give it a
setup script at `.ivar/setups/api.sh`. Write it yourself, or let
`/ivar-repo-setup` inspect the repo and write it for you.

```sh
ivar repo setup api        # runs .ivar/setups/api.sh against api's worktree
```

Commit it. It is part of the hall, and it is what makes your teammates' `ivar
sync` produce a working checkout instead of a bare one.

Declare the MCP servers your agents use. `figma`, `linear` and `slack` are known
names; any other HTTP server takes `--url`, and a stdio server takes
`--command` with its arguments after `--`:

```sh
ivar mcp add figma
ivar mcp add sentry --url https://mcp.sentry.dev/mcp
ivar mcp add files --command npx -- -y @modelcontextprotocol/server-filesystem .
ivar mcp auth figma
```

`ivar mcp add` writes the server into `ivar.json` and into each provider's
MCP config (`.mcp.json`, `opencode.json`, `.omp/mcp.json`,
`.codex/config.toml`). Every server, stdio included, reaches every provider
through the entry `ivar mcp proxy <server>`, so no provider logs in by itself.
`ivar mcp auth` then opens your browser once per server, and every provider the
hall lists can use the login. `ivar` keeps the tokens in
`.ivar/secrets/mcp-tokens/`. A client issued with a secret belongs to this
machine and stays in `.ivar/secrets/mcp-clients/`; only a public client is
recorded as the server's `oauth` block in `ivar.json`. When a server has no
client for this machine, `ivar mcp auth` registers one; a server that refuses
the client gets a new registration and one retry. A server `ivar` finds no
client for fails with `mcp.no_client`. A stdio server needs no login.
Slack is logged in with its partner client for Claude Code.

Some HTTP servers have no login and take a fixed key in
`Authorization: Bearer <key>`. Pipe or redirect the key into
`ivar mcp auth <server> --token-stdin`: `ivar` checks it with the server and
keeps it with the tokens, outside git.

Tokens, clients and client secrets stay under `.ivar/secrets/`, outside git.
`ivar mcp edit` replaces a server's URL or command, and `ivar mcp remove`
takes it out of `ivar.json` and every provider config. `ivar mcp remove` also
deletes the stored tokens and this machine's client, and so does `ivar mcp edit`
when the URL or the transport changes. A token goes only to the URL it was
issued for: after a server's `url` changes in `ivar.json` by hand or by a pull,
run `ivar mcp auth <server>` again.

Tokens and confidential clients are never committed or shared: a teammate who
clones the hall runs `ivar mcp auth <server>` once for each server that needs a
login, and gets a client of their own where the server issues one.

Every stage of a feature runs on the model of your session. To plan, implement or review with another
one, ask your agent to choose the models for this hall: see
[Choosing a model for each stage](guides/model-routing.md). It is optional, and you can do it later.

Then commit and push the hall:

```sh
git add ivar.json .gitignore HALL.md CLAUDE.md AGENTS.md .ivar/setups && git commit -m "hall: api, web, docs"
git push
```

`HALL.md` and the alias symlinks are committed with the hall — a teammate's
`ivar sync` repairs them from there. If a provider's alias ever exists as a
regular file (a legacy hall), `sync` preserves it and asks you to consolidate
its instructions into `HALL.md`; a provider *removed* from `providers.available`
by hand has its alias path deleted on the next sync, even if it is a regular
file.

Everyone else now runs the two commands in [Joining a hall](#joining-a-hall).

## What to read next

- **[Day to day](guides/day-to-day.md)** — the loop: feature → promote → session
  → deliver.
- **[Why not just `git worktree`?](why-not-worktree.md)** — if you are still
  weighing whether this earns its place.
- **[Command reference](reference/commands.md)** — when you know what you want.
