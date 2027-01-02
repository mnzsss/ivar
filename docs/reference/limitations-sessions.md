# Limitations of sessions, sandboxing and providers

What a session does and does not enforce, and what differs by provider. See [Limitations and failure modes](limitations.md) for the rest of `ivar`.

## Execution sandboxing and provider control

On Linux (kernel >= 5.13 with Landlock support), Ivar applies a kernel-enforced
write sandbox (`Landlock`) to the provider process before running it. Filesystem
writes outside the session's writable set (the view directory, feature directory,
descendant feature directories, and promoted worktrees) are denied directly by the
kernel, even from arbitrary shell commands and grandchild subprocesses. For feature
sessions, directory grants on `.ivar/features/` and promoted repo directories enable
dynamic child feature creation and promotion mid-session. The cost: Bash inside a
feature session can, at the kernel level, write any feature's record under
`.ivar/features/` and any worktree of those repos, including the read-only
default-branch checkout, whose write bits are cleared on its root only. Edit and Write
stay limited to the feature's subtree by `ivar guard`. Every sandboxed session is also
granted `.ivar/secrets/mcp-tokens/`, and nothing else under `.ivar/secrets/`, so that the
MCP proxy can lock and store a refreshed token. The consequence: the session's processes,
which can already read `.ivar/secrets/`, can also change a token file. `ivar guard` still
refuses a file tool there. When context telemetry is on, they are also granted
`.ivar/context/mcp-health/`, where the HTTP MCP proxy keeps the last `tools/call`
outcome per server (no payload). A session's agent can forge a "last success" there.
`ivar guard` still refuses a file tool. They are also granted `.ivar/skills-staging/`,
where `ivar skill add` and `ivar skill update` assemble a skill before moving it into
`.ivar/skills/` or `.ivar/skills-local/`; `ivar guard` still refuses a file tool there.
For commands with `-g`, a sandboxed session also writes throughout
`~/.ivar/global/` and the skills folder of every chosen agent; `ivar session start`
creates missing folders. On every system, `ivar guard` lets file tools edit
`~/.ivar/global/repo/skills/` and `~/.ivar/global/repo/instructions/AGENTS.md`,
directly or through an agent link, in or outside a session. In a Linux session
with Landlock, creating an instructions link fails with
`skill.global.instructions_failed` in an agent configuration folder that the
sandbox does not grant to the session's own provider, such as another chosen
agent's folder. Run `ivar skill sync -g` outside the session to create the link.

Remote preference checks write their downloaded objects and notice state inside
the session view. The checks run under Landlock with the existing permissions.

These cases also need a command outside the session:

- An agent chosen with `ivar init -g` after the session opened: its links are
  created by `ivar skill sync -g` outside the session.
- An agent skills folder that is itself a link outside the agents' skills
  folders: the sandbox does not grant it, the command warns with
  `skill.global.folder_failed`, and `ivar skill sync -g` outside the session
  repairs its links.
- On Linux 5.13 through 5.18, creating, adding, updating, detaching from GitHub
  or removing a skill: Landlock there cannot move a file between folders, and
  these operations use `staging/`.

On non-Linux platforms (such as macOS) or older kernels, Ivar runs without kernel
sandboxing and relies on the advisory tool guard. A session opened with the `t3`
provider never has the Landlock sandbox on any platform: its agent is a child of T3
Code, not of Ivar, so only the tool guard hook enforces the writable set.
Ivar does not control or schedule native provider subagents. The active provider
creates, schedules, monitors, and synthesizes subagents. The Run Receipt records exact
baseline and final snapshot evidence for audit, but it neither attributes individual
writes nor reverts them.

## Scheduled agents

- Linux with a systemd user instance only.
- A cron expression that restricts both day-of-month and day-of-week is
  refused, because cron and systemd disagree on how to combine them.
- Membership of the `docker` group is root-equivalent. Prefer rootless Docker;
  `ivar doctor` warns when the daemon runs as root.
- An `access: feature` agent given a git host in `network` and a token in
  `secrets` can push from inside the container. Pushing is meant to happen on
  the host through `deliver`; do not grant such secrets.
- An agent file that fails to load when its timer fires leaves no receipt. Its
  error is only in the systemd journal: `journalctl --user -u <unit>`.
- `runtime: host` bounds writes only. The run reads whatever your user can
  read and reaches any host on the network. Git gets no credential helper
  and no credential variables, but SSH keys, `~/.config/gh` and the sockets
  in `/run/user/<uid>` stay reachable, so an agent could push with a key it
  can read. Every host run, unattended ones included, can also change a token
  file under `.ivar/secrets/mcp-tokens/`, which it is granted for the MCP
  proxy. Linux with Landlock (5.13+) only.
- A `runtime: host` agent uses a private copy of the tool's login under
  `.ivar/agents/state/`. Your own tool config is never writable from the
  run; only a refreshed login file is written back to it after the run.

## Session write guard: Enforcing (Linux) vs Advisory (Everywhere)

Protection operates in two distinct tiers:

1. **Kernel write enforcement (Linux):** On Linux systems supporting Landlock,
   `ivar session start` launches the provider process under an irreversible
   write-only Landlock sandbox. Any attempt to modify, create, or delete files
   outside the session's allowed roots fails with `EACCES` (`Permission denied`)
   at the syscall level.
2. **Advisory tool guard (All platforms):** The `ivar guard` hook intercepts
   structured tool writes (Write, Edit, ApplyPatch, device writes) before execution.
   Its primary role is **diagnostic legibility**: when an agent attempts an illegal
   write, the guard returns the session's current `writable set: ...` so the agent
   understands why the path is disallowed and can ask for repo promotion, rather
   than receiving an opaque OS permission error. When no session resolves from the
   cwd or the target path, the guard lists the scratch directories of live sessions
   belonging to the target feature if any. When the target lies in a promoted worktree
   of a feature, the denial also names the feature and the command
   `ivar session connect --feature <feature> --create`, then to write through the session's view dir.

### Multi-target structured writes and device tools

The guard inspects all targets affected by a single tool invocation:
- **Multi-target structured writes:** Hashline section headers (`[path#tag]`), `MV` destinations, and apply-patch headers (`*** Add File:`, `*** Update File:`, `*** Delete File:`, `*** Move to:`) are extracted from `args.input`. A multi-target write is allowed only if every target is allowed; otherwise, the denial names the first disallowed target.
- **Device and direct tools:** Writes to `xd://ast_edit` or direct `ast_edit` tool invocations inspect the literal directory prefix of each path pattern in `paths[]`. Writes to `xd://lsp` or direct `lsp` tool invocations with mutating actions (`rename`, `rename_file`, `request`, or `code_actions` with `apply: true`) check the target file (and destination path for `rename_file`). Read-only actions and dry renames (`apply: false`) are allowed. Unparseable device content fails closed (denied).
- **LSP rename residual:** An allowed `xd://lsp` rename can rewrite symbol references in files outside the session's writable set on platforms without Landlock enforcement.

On platforms without Landlock (e.g. macOS), the advisory hook is the primary line of
defense for structured tools. Its effectiveness depends on the provider honouring the
hook protocol:
- **Claude Code:** The guard exits 0 with `permissionDecision: deny` in the JSON body.
- **OpenCode:** The guard exits non-zero to signal tool rejection.
- **OMP:** The guard exits non-zero with the denial reason on stdout.
- **Codex:** The guard always exits 0. A deny is `permissionDecision: "deny"` with the reason in
  the JSON body; Codex rejects `permissionDecision: "allow"`, so an allow carries no decision,
  only `additionalContext` or `{}`. Measured against codex-cli 0.172.0.

On an allow, the guard's output also carries the repository instructions for the
touched paths: `additionalContext` in the JSON body for Claude Code and Codex, stdout for
OMP and OpenCode. A deny never carries them.

## Repo view captures the mouse

`ivar feature view` and `ivar repo view` ask the terminal for mouse reports for as
long as the view is open, and restore the terminal when it exits. A terminal on the
alternate screen turns the wheel into arrow keys unless the application captures
the mouse, so without capture every wheel notch would be typed into the focused
shell. With capture the wheel scrolls the panel's scrollback and the shell never
sees it.

What that costs:

- **The terminal's own selection and click handling no longer see the mouse.**
  Dragging inside the panel selects in the view instead. Holding `shift` while
  dragging still uses the terminal's native selection in terminals that offer it.
- **Copying relies on the terminal accepting OSC 52.** The in-app selection is
  sent as an OSC 52 sequence, capped at 100,000 bytes; a larger selection is not
  copied. A terminal that ignores OSC 52 does not get the text that way, so the
  view also pipes it to the first of `wl-copy`, `xclip`, `xsel` or `pbcopy` that
  starts. If the terminal ignores OSC 52 and no tool starts, nothing reaches the
  clipboard.
- **A terminal that refuses mouse reports** keeps sending arrow keys for the
  wheel, and they are typed into the focused shell.

## Repository instructions in sessions

`ivar guard` delivers the linked repos' own instruction files on the path of each
tool call (see [Concepts](../concepts.md)). What it can and cannot see:

- **Touched paths come from the tool input.** File-path fields, the working
  directory, and the words of a shell command: after `&&`, `||`, `;`, `|`, `&`,
  parentheses and newlines, the target of `cd` (followed for later words),
  `--opt=path`, `-C path`, and glob words expanded through the view dir (at most
  50 matches). Words containing `$` or a backtick are skipped, so a path the shell
  builds at run time is not seen; the pointer list in the session's instruction
  file is the fallback.
- **Claude Code inlines about 10,000 characters of context per hook.** The guard
  entry and five slice entries in `.claude/settings.json`
  (`ivar guard --provider claude-code --slice 1` to `--slice 5`) each carry
  9,500 characters of one context computed once per tool call, so up to 57,000
  characters per call arrive whole. Beyond that, the context is cut and the last
  slice names only the files the cut reached, so the agent can read them. Those
  files are not marked as received, so a later call sends them again. A slice
  entry never decides: a deny from the guard entry still blocks the call.
- **Halls must run `ivar sync` after upgrading ivar.** The slice entries live in the
  hall's `.claude/settings.json`, which `ivar sync` rewrites. A hall synced by an
  older ivar keeps the old hooks until then. A session's view links that file, so
  the next tool call after the sync picks up the new hooks.
- **Claude Code's main agent is keyed by its session id.** Instructions that
  `/compact` or `/clear` removes from the conversation are not sent again until
  the file changes, because the guard still records them as received.
- **The glob cap limits matches, not the directory read.** A glob word in a shell
  command is expanded by reading the directories it names. At most 50 matches
  count as touched, but a large directory is still read in full to find them.
- **OpenCode's `glob` does not traverse the view dir's repo symlinks** (`app/**`
  finds nothing), so a model that globs first may conclude a repo is empty. Reads
  and shell commands still deliver the instructions.
- **OpenCode's default `researcher` model ignores long instruction context.** In
  live evaluation it answered from a 24 KB instruction file 0 times out of 3 even
  though the whole file was delivered; `router/implementer` answered 2 out of 2.
  That is model quality, not delivery.
- **Delivery state lives in the view dir**, at
  `<view>/<config dir>/ivar/instructions/`, the only place the guard can write
  under the OMP Landlock sandbox. It dies with the view dir, so a new session
  receives every file again.

## Provider-specific capabilities and limitations

- **Session resume:** Claude Code supports resuming prior sessions (`--resume`).
  Codex resumes with `codex resume --last`. OpenCode and OMP do not support session
  resume; `ivar session start --resume` will reject attempts to resume with these providers.
- **MCP login scope:** `ivar mcp auth` keeps one login per server per hall, in
  `.ivar/secrets/mcp-tokens/`, and a client issued with a secret per machine,
  in `.ivar/secrets/mcp-clients/`. Another hall or another machine logs in
  again, and registers its own client where the server issues one. `--provider` and `--all-providers` are accepted and change
  nothing about that login. `--force` logs in again over a valid stored token.
  A token goes only to the URL it was issued for: after a server's `url` changes
  in `ivar.json`, run `ivar mcp auth <server>` again. This machine's client
  records the URL it was registered for too, and is not reused for another
  one: `ivar mcp auth` registers a new client.
- **MCP fixed key:** a server with no OAuth login that takes
  `Authorization: Bearer <key>` gets its key with
  `ivar mcp auth <server> --token-stdin`, which reads it from a pipe or a file.
  No other header is supported.
  - The command sends one `initialize` with the key to the server's `url`, with
    30 seconds to answer and no redirect followed. A 401 or 403 stores nothing
    (`mcp.key_refused`); any other answer but a 2xx, or none, stores the key
    and warns (`mcp.key_unchecked`).
  - The key is kept in `.ivar/secrets/mcp-tokens/`, never in `ivar.json`. It
    replaces any login or key stored for the server.
  - `ivar.json` does not say that a server takes a key, so each machine stores
    its own. Without one, `ivar mcp status` reads `not-required`.
  - Once the server answers 401, the key reads `expired`; store a new one.
- **MCP proxy:** for every server in `ivar.json`, HTTP or stdio, every provider
  runs `ivar mcp proxy <server>`, with `ivar` found on `PATH`. A stdio server's
  command runs from the hall root. On Linux the proxy becomes that command, so
  signals sent to the proxy reach the server. Elsewhere (macOS) the proxy
  spawns the command and waits for it: the server ends when its stdin closes,
  and a signal sent to the proxy does not reach it.
  - Messages a server sends inside a response stream are forwarded.
  - Messages it would send outside one, on the standalone event stream, are not forwarded.
  - The proxy never opens a browser. With no usable token it answers each
    request with an error naming `ivar mcp auth <server>`, and also
    `ivar mcp auth <server> --token-stdin` for a server that declares no login.
  - It refreshes the access token before it expires, and once more when the
    server answers 401. After a reboot the stored login is used again for as
    long as the server's refresh token is valid. A server that issued no refresh
    token needs a new login when the access token expires.
  - When a refresh is refused (HTTP 400 or 401, as for a revoked or expired
    refresh token), or the server answers 401 to a token with no refresh token,
    the stored token is marked expired, and `ivar mcp auth <server>` logs in
    again without `--force`. A refresh that gets no answer, or a 5xx, leaves the
    token as it is, and the next request tries again.
  - When a server that uses the `initialize` handshake forgets the session, the
    proxy starts a new one and repeats the call; you do nothing.
  - `ivar mcp status` and `ivar doctor` report the hall's stored token, the same
    for every provider, without contacting the server: after a revocation they
    report `authenticated` until the proxy next tries the token. They report
    `expired` once a refresh is refused, or the server rejects a token that has
    no refresh token. If the refresh still works but the server rejects the new
    token, the state stays `authenticated` and the proxy asks for
    `ivar mcp auth <server> --force`.
  - Slack is logged in with its partner client for Claude Code.
- **MCP servers `ivar` cannot start a login for:** a server that offers `ivar`
  no client, or whose OAuth metadata cannot be reached or read, fails with
  `mcp.no_client`, and `ivar mcp auth` says why. No provider's own login command
  runs: every provider reaches the server through the proxy. A failure after the
  browser opened is a failure.
  - **Addresses:** `ivar mcp auth` opens in the browser, and sends the code or a
    token to, an `https` address only. A server whose `url` in `ivar.json` is
    `http` may also name `http` addresses. An address with a space or a control
    character, or with no host, is refused. An issuer, authorization, token or
    registration address that is not allowed fails as `mcp.no_client`, naming
    `mcp_oauth.endpoint_refused`, before anything is opened or sent to it. A 401
    pointing to metadata at such an address is read as naming none, so the
    server's well-known locations are asked. A metadata request of an `https`
    server is not redirected to `http`, and the `initialize`, registration and
    token requests follow no redirect at all. A token refresh checks the stored
    token address too: after an older login saved one that is not allowed, run
    `ivar mcp auth <server> --force`.
  - **Time limit:** discovery, all its requests together, gives up after 30
    seconds, and the client registration after another 30, with
    `no answer within 30s`. Neither limit can be configured.
  - **Credential replacement:** `ivar mcp auth` skips the login while the hall's
    token is valid, unless `--force` is given.
  - **`--live`:** `ivar mcp status --live` is accepted and changes nothing: no
    provider holds a token of its own for a hall server.
