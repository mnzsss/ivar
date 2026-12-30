# Limitations and failure modes

What `ivar` does not do, and what breaks when you push on it. This page exists so
you find these here rather than by hitting them.

`ivar` isolates two things: **the filesystem** and **ports**. Everything below is
something outside those two.

The rest of the limitations are grouped by topic:

- **[Sessions, sandboxing and providers](limitations-sessions.md)** — the kernel
  sandbox and where it does not apply, scheduled agents, the session write guard,
  repository instructions, the repo view's mouse capture and what each provider can do.
- **[Delivery and the default branch](limitations-delivery.md)** — pushing across
  several remotes and what protects the default branch.
- **[Codebase graph](limitations-graph.md)** — indexing and plain-text bounds.
- **[Session capture](limitations-capture.md)** — what capture does not record, what it
  costs and how long it keeps it.
- **[Memory](limitations-memory.md)** — the limits of the page index, the memory MCP
  tools, handoffs and script approvals.

## Shared daemon state — the big one

A `git worktree` gives every feature its own files. It does not give them their own
Postgres.

Two features promoting the same repo get two worktrees, two dev servers, two
distinct ports — and **one shared database**. Run a migration in one and the other
one sees it. Truncate a table in one and the other one's tests fail.

`ivar` does not solve this, and the honest reason is that the only general
solution is a container per environment, which `ivar` rejects by design: the whole
mechanism is real directories on your real filesystem that your real editor and
your real `lazygit` can open.

**What `ivar` gives you instead is the hook.** Each repo can carry a **session
hook** at `.ivar/setups/<repo>.session.sh`, run on every `ivar session start`,
in that repo's worktree, with the session identifier in its environment. The
person who knows how to isolate that repo is the person who wrote it — so `ivar`
hands them the seam rather than guessing.

Note which file this is. The setup script next to it
(`.ivar/setups/<repo>.sh`) is receipt-gated and runs about once per worktree —
right for `pnpm install`, useless for a database that must come up every session.
The hook is ungated and runs every time. A hook that fails warns and the session
still opens.

Two recipes that work:

```sh
# docker compose: one project name per session, so volumes do not collide
export COMPOSE_PROJECT_NAME="${IVAR_SESSION_ID}"
docker compose up -d

# postgres: one database per session
createdb "app_${IVAR_SESSION_ID}"
export DATABASE_URL="postgres:///app_${IVAR_SESSION_ID}"
```

That is not a workaround. It is the boundary: `ivar` owns worktrees and ports;
the repo owns its own state.

## Ports are reserved, not proxied

A session gets a range of ports reserved in `state.json`, and `ivar` writes them
into the session environment. That stops another `ivar` session from being handed
the same port. It does not make a process bind correctly, and it does not proxy
traffic.

A server that ignores the assigned port can still collide with another process.
A process that dies leaves its reserved port unavailable until the session is
stopped or cleaned up. `ivar status` reports the reservation; it cannot inspect
arbitrary processes to prove the port is free.

## Writable worktrees are shared within a feature

Promoting a repo makes its feature worktree writable. Every session on that
feature points at that same worktree. This is intentional: sessions cooperate on
one branch, rather than silently diverging into per-agent branches.

It means `ivar` does not prevent two agents from editing the same file. Git
serialises individual operations; it does not resolve concurrent intent. Use
coordination, reviews, or isolated branches when you need stronger separation.

## Local state is disposable

Folders like `skills/`, `skills-local/`, and `setups/` are managed or personal;
everything else under `.ivar/` is local derived state.
Removing it costs a re-clone and session recreation, not committed work. Do not
put source files, plans, secrets you need to share, or irreplaceable artifacts
there. This applies to a hall's `.ivar/`. Your home `~/.ivar/global/` holds
global skills; unsent changes have no other copy. See the [global skills on-disk
format](on-disk-format-global.md).

## Planning in Linear

A feature [planned in Linear](../guides/linear.md) needs the network and your
login at each gate, wave and delivery. `ivar` reads one issue, its sub-issues and
one analysis document, from one Linear server per hall.

- It never writes to Linear. When your agent has no Linear tools, the text and
  the status of the issue stay as they are.
- It copies text only. An image or a file in the issue stays a link, without the
  signature Linear adds to it on each read, so open the file from the issue.
- A feature planned on disk cannot move to Linear, or back.
- A short-path feature that lost `planning/linear.json` looks like one planned on
  disk, because no copied file is left to say otherwise.

## A feature can span only registered repos

`ivar` cannot promote a repository it does not know about. Register it first with
`ivar repo add`; a path that merely happens to contain a Git checkout is not part
of the hall.
