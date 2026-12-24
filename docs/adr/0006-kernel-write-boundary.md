# ADR-0006 — Kernel-Enforced Write Boundary via Re-Exec Launcher

- **Status:** accepted
- **Date:** 2026-09-07

## Context

ADR-0003 established the "env by process, guard by hook" architecture. In that design,
`ivar guard` acted as a pre-tool hook to reject writes outside the session's writable
set. However, hook-based enforcement suffered from critical limitations:
1. It depended on the AI harness/provider faithfully invoking and respecting the hook.
2. It could only inspect known structured file tools (`Write`, `Edit`), leaving shell
   commands (`Bash`) and subprocesses unconstrained.
3. Hook-level heuristics required maintaining an endless matrix of harness-specific tool
   names and payload schemas.

We need a true kernel-enforced write boundary on supported operating systems without
violating Ivar's core invariant: `unsafe_code = "forbid"` (`Cargo.toml:77`).

## Decisions

### D1 — Re-exec launcher subcommand (`ivar session sandbox`)

Applying a Linux Landlock ruleset is irreversible and inherited by all future threads
and child processes. Because `ivar` must continue writing session state (`state.json`,
receipts) and driving the TUI, `ivar` itself cannot be restricted.

Because `portable-pty`'s `CommandBuilder` does not offer a `pre_exec` hook, and standard
library `pre_exec` requires `unsafe`, `ivar session start` spawns a hidden re-exec
launcher: `ivar session sandbox --session <id> [--resume] -- <provider> [args...]`.
The launcher child resolves the session's record and its authoritative `WritableSet`
from disk, rebuilds the provider's own invocation from them — provider-native
arguments, the `IVAR_*` session environment, MCP secrets, and the View Dir as the
working directory — then builds and applies the Landlock ruleset to itself and calls
`std::os::unix::process::CommandExt::exec` through `infra::proc::exec`. Calling
`exec()` is 100% safe Rust, replaces the launcher with the provider process, and
preserves the Landlock sandbox across `execve`.

The launcher is the one place that knows what launching a provider means, so a
session started detached and one started under the TUI run the same command. It
accepts only the session provider's own binary; any other program is refused.

### D2 — Write-only handled access rights

The Landlock ruleset declares only write-class access rights (`AccessFs::from_write`).
Read-class rights (`ReadFile`, `ReadDir`, `Execute`) are never declared as handled.
Because Landlock only restricts handled categories, all filesystem reads and binary
executions remain ambient. Promoted and unpromoted repositories alike remain readable
without explicit allowlisting.

Where supported (ABI >= 6), `Scope::Signal` and `Scope::AbstractUnixSocket` are applied
best-effort to isolate processes.

### D3 — Explicit write footprint

In addition to the session view directory, feature directory, and promoted worktrees,
the sandbox explicitly grants write rights to paths required for normal tool operation:
- The backing Git store (`.bare/`) of promoted repositories and their objects/refs.
- `/dev/null` (required for standard UNIX I/O redirection and Git operations).
- System temporary directories (`/tmp`, `$TMPDIR`).
- Provider-specific state directories (e.g. `~/.omp/`, `~/.claude/`, `~/.local/share/opencode/`).
- Shared build cache (`.ivar/cache/`) when configured.
- The MCP token directory (`.ivar/secrets/mcp-tokens/`), and nothing else under
  `.ivar/secrets/`: the MCP proxy runs under this ruleset and rewrites a token there. The
  grant is not part of the `WritableSet`, so `ivar guard` still refuses a file tool on it.
  Accepted cost: a session's processes, which can already read `.ivar/secrets/`, can change
  a token file. A `runtime: host` agent run is granted the same directory.
- The MCP health directory (`.ivar/context/mcp-health/`): the HTTP MCP proxy runs under this
  ruleset and records there the last `tools/call` outcome per server, with no payload. The
  grant is not part of the `WritableSet`, so `ivar guard` still refuses a file tool on it.
  Accepted cost, approved by the maintainer: a session's agent can write that directory and so
  forge a "last success". The summary is a diagnostic hint, never a gate. A `runtime: host`
  run is not granted it, so its proxy keeps no summary.
- The skill staging directory (`.ivar/skills-staging/`): `ivar skill add` and
  `ivar skill update` assemble a skill there and then move it into `.ivar/skills/` or
  `.ivar/skills-local/`, so they work inside a session. The grant is not part of the
  `WritableSet`, so `ivar guard` still refuses a file tool on it.
- Global skills: `~/.ivar/global/` and each chosen agent's home skills folder,
  for commands with `-g` to work inside a session. Accepted consequences are in
  [ADR-0020](0020-global-skills-in-a-git-folder-of-the-person.md).

### D4 — Advisory hook demoted to diagnostic role

`ivar guard` and harness hooks are retained on all platforms. On Linux with Landlock,
the hook fires before tool calls to provide friendly diagnostic error messages
(`writable set: ...`) rather than letting the agent encounter an uninformative raw
`EACCES`.

### D5 — Graceful degradation on non-Linux platforms

On macOS (`x86_64-apple-darwin`, `aarch64-apple-darwin`) or Linux kernels without
Landlock support (or returning `EOPNOTSUPP`), `Sandbox` detects unavailability, logs/reports
degraded status, and executes the provider without ruleset restrictions. Absence of kernel
sandboxing is never a fatal error.

### D6 — `no_new_privs` side effect

Applying Landlock without `CAP_SYS_ADMIN` automatically sets `no_new_privs` on the
sandboxed process. Descendant processes cannot acquire new privileges via setuid/setgid
binaries.

## Consequences

- The write boundary is enforced by the Linux kernel; agents cannot escape via shell
  scripts, Python one-liners, or child processes.
- Zero `unsafe` code added to the codebase.
- ADR-0003's observation that "the hook is the error message, not the barrier" becomes
  the deliberate architectural reality.
- Non-Linux platforms continue to rely on the advisory hook layer.

### Amendment: Descendant and Subfeature Write Grants

To support subfeature orchestration from a parent feature session without requiring an
unsandboxed broker:
1. The kernel Landlock sandbox grants directory-level write access to `.ivar/features/`
   and `.ivar/repos/<repo>/` for all repositories promoted by the parent at launch.
2. The dynamic `WritableSet::from_session` hook evaluates the descendant feature tree on
   every tool call, restricting structured file edits (`Write`, `Edit`) to the parent
   feature and its active descendants.
3. Unpromoted repositories stay outside the kernel grant; sibling and ancestor features
   stay outside the hook's set.
4. Accepted cost: Landlock cannot exclude sub-paths or add rules after restrict, so Bash
   in a feature session can write other features' records and any worktree of the promoted
   repos, including the default-branch checkout. Rejected alternatives: an unsandboxed
   orchestrator session, and an unsandboxed ivar broker.
