# Limitations of delivery and the default branch

What `ivar` does when it pushes, and what protects the default branch. See [Limitations and failure modes](limitations.md) for the rest of `ivar`.

## No atomic push across N remotes

`deliver --land` merges every promoted repo locally or none of them — that part
is atomic, because it is local. The pushes that follow are independent network
operations against independent remotes, and no protocol makes them one
transaction.

"Atomic locally" is enforced by compensation, not by a transaction: the repos
have separate Git directories, so there is nothing to commit or abort across
them. Land records each default's original commit before merging, and if any
repo's fast-forward fails, it resets the ones already merged back to those
commits. That compensation can itself fail — a repo it could not restore is
named in `deliver.land_rollback_failed`, alongside the merge failure that
triggered the rollback. When that happens the batch is genuinely half-landed,
and the failure says so rather than reporting all-or-nothing it did not
achieve.

The honest failure mode: every repo's default carries the change locally, and
one of them did not reach its remote. `deliver.land_push_failed` names the repo;
the local default is ahead of its remote until pushed. Rerunning the land is
safe — a repo already merged is already a fast-forward no-op.

`ivar` does not roll back merges that succeeded to match a push that failed.
Reverting shared history to compensate for a network error is worse than an
unpushed commit.

## A rebased branch is force-pushed only over the tip the preview showed

`deliver` pushes a feature branch normally. When the remote branch's tip is not
an ancestor of the local branch (after `ivar feature rebase`, or when another
tool pushed the branch), a plain push would be refused as non-fast-forward. The
preview reads that tip and records it as `replaces_remote_tip`, which is part of
the fingerprint. It lists the replacement under the repo's pending work
(`replaces remote commit <sha>; will be pushed with --force-with-lease over
<sha>`, with ` since the last delivery` when the tip is what ivar last pushed).

Approving the fingerprint approves the force-push, including discarding commits
that exist only on the remote. Apply pushes with
`--force-with-lease=<ref>:<sha>` over exactly that tip, then opens or updates
the PR and records `delivered_sha`.

- **The remote moved after the preview:** apply recomputes the preview, sees a
  different fingerprint and refuses with `deliver.fingerprint_mismatch` before
  any push.
- **The remote moved between that check and the push:** the lease fails and the
  delivery reports `deliver.push_failed` with the `deliver.force_with_lease`
  fix.
- **The preview could not read the tip** (the remote did not answer): nothing
  is forced.

`deliver --land` pushes a default branch and does not take this path.

## A moved base blocks the preview

A repo that opens PRs (a GitHub remote without a `ref_prefix`) is checked
against its base before anything is pushed. The preview lists a blocker when the
branch is no longer built on the base's current remote tip, when the base is gone
from the remote, or when the remote did not answer. Apply refuses the delivery
and pushes nothing. The fix for a moved base is
`ivar feature rebase <feature> --repo <repo>`. Apply checks again for the window
between preview and apply; a base that moved then changes the fingerprint, so
the delivery is refused as drifted. Repos that only push have no PR and no base
check.

## The base `deliver` counts from

The preview counts "commit(s) not pushed" from `origin/<default>` when that tracking
ref is newer than the local default branch (the local branch is its ancestor), else
from the local default branch. `feature rebase` replays onto the remote tip and leaves
the local default branch where it was, so the newer ref keeps upstream commits out of
the count and the fingerprint. The check reads local refs only.

## What protects the default branch

Protection is layered, and the layers are not equally strong. Each one below
states what it stops and what it does not.

**The structured-tool guard** denies Write, Edit, MultiEdit, NotebookEdit, and
the patch tools when their target is outside the session's writable set. Tool
names are matched after normalising case and separators, so `notebook_edit` and
`NotebookEdit` are the same tool. This layer acts as the advisory diagnosis
mechanism for tool calls, providing immediate actionable feedback to the agent.

**A Discovery Session resolves to a set holding the view dir alone.** A session
with no promoted feature may write its own notes and nothing else. This closes a
gap where a session with no feature previously resolved to no set at all, which
disarmed the guard entirely.

**Shell commands are governed at the kernel boundary on Linux.** On Linux,
Landlock restricts the spawned shell and all child processes at the syscall
layer. On platforms without Landlock, and for agents `ivar` did not launch (a
T3 Code subagent started at the hall root), shell writes outside promoted
worktrees are not blocked in general: pattern-matching arbitrary shell syntax is
unreliable.

**The hook layer denies shell commands that reach a default-branch checkout.**
One narrow exception: a shell command whose cwd, `cd` or `git -C` directory,
program or path argument lands in `.ivar/repos/<repo>/<default-branch>` is denied unless
every command in it is on a read-only allowlist (`git log`/`status`/`diff`/`show`
and other read subcommands, `git remote` (list, `-v`, `get-url`, `show`),
`git config <key>`, `git clone` whose destination is outside every default
checkout, `gh <noun> list`/`view`/`status`/`diff`/`checks`, `rg`, `cat`, `ls`, `du`,
`cmp`, `diff`, `comm`, `md5sum`/`sha1sum`/`sha256sum`, `od`, `sed -n`, `find` without
an action that writes (`-exec` counts as the command it runs),
`cargo test`/`check`/`build`/`clippy` without `--fix`, and `<program> --help` or
`--version`) and has no option that writes a file or runs a program, such as
`sort -o <file>`. A program written as a path counts only when the path starts with
`/`, `~/` or `$HOME/` and does not go through `.ivar/`: anything else, such as `./ls`,
may be a script of the repository. Loops are not on the list: the path is in a variable the hook cannot
follow. A `>` redirection other than to `/dev/null`, `$(...)` or a backtick counts as a
write.

The path may start with `~/`, `$HOME/` or `${HOME}/`, which the guard replaces by the
home of the process (with no home, nothing is replaced). It may also come after the `=` of an
option (`--output=<path>`) or of a variable (`GIT_DIR=<path>`), after `cd` options (`cd -P <path>`),
or glued to `$(` or a backtick. A command that only keeps the path, such as `export`, `local`,
`declare`, `typeset`, `readonly` or `alias` with a variable, is allowed. The guard expands
when in doubt, so a folder literally named `~` is refused, and quotes do not hide a path.
Inside `$(...)`, backticks, `( ... )`, `[ ... ]` or a loop, even a read that names a
checkout is denied. The command is read by a shell parser, but the text inside `$(...)` or
backticks is a whitespace split, so a quoted path with spaces can slip past it. A path in
another variable, `~user/`, brace lists (`{a,b}`), wildcards, `bash -c "..."`, `eval` and
what a script does inside are not seen. It catches an agent editing `main` by mistake and will
not stop a determined process.

**The hook layer warns, and does not block, on destructive shell commands.**
When the guard allows a shell call that contains `rm` with recursive and force
flags, `git push --force`/`-f`/`--force-with-lease`, `git reset --hard`,
`git clean -f`, `git branch -D`, `git checkout -- .`, `git restore .` or `sudo`,
it adds a short factual warning to the call's context, beside the repository
instructions. A denied call gets only its denial reason. A command inside quotes
(`echo "rm -rf /"`) does not warn. The list is fixed, not configurable, and the
warning is not recorded as an observation.
`ivar:policy` blocks are protected against file-edit tools only (`Edit`, `MultiEdit`, `Write`, `apply_patch` and their OpenCode and OMP equivalents), not against shell writes.
**The pre-commit hook is deterministic and does not depend on the provider.**
`ivar sync` installs a `pre-commit` hook that refuses any commit on a repo's
default branch, however that commit is invoked — through a tool call, through
Bash, or by hand. It lives in `<bare>/ivar-hooks/` and is selected per worktree
via worktree-local `core.hooksPath`, so a project's own hook manager (husky and
similar, which write `core.hooksPath` into the shared config during
`pnpm install`) does not displace it, and feature worktrees keep the project's
hooks. Because it is worktree-local, it binds the default-branch worktree only.

`ivar feature deliver` commits onto the default branch by design when landing with the
squash strategy, and passes `--no-verify` at that one call site. This is not a
general escape hatch: there is no environment variable and no configuration that
turns the hook off.

**The read-only guard is applied to the worktree root only.** It is not applied
recursively, because worktrees are full of files hardlinked out of a package
manager's content-addressed store, and `chmod` acts on the inode: recursing
would change permissions inside that store and inside every checkout sharing it.
A root-only guard stops files being created or removed in the worktree; it does
not stop an existing tracked file from being modified in place.

### What is not covered

- **File metadata operations.** Landlock handles file content and directory structure
  modifications (`open` with write flags, `mkdir`, `unlink`, `rename`, `rmdir`). It
  does not restrict metadata operations such as `stat`, `chmod`, `chown`, `utime`,
  or `flock`.
- **Platforms without Landlock.** On macOS and older Linux kernels (< 5.13), kernel
  sandboxing is unavailable; protection degrades gracefully to the advisory tool guard.
- **T3 Code sessions.** A session opened with `ivar session start --provider t3` has no kernel sandbox on any platform, including Linux with Landlock; the notes on shell writes and structured tools in "Session write guard: Enforcing (Linux) vs Advisory (Everywhere)" and "What protects the default branch" apply to it as they do to a platform without Landlock.
- **Repositories outside the hall.** Protection is installed by `ivar sync` on
  repos declared in `ivar.json`. A clone made by hand elsewhere has none of it.
- **`git commit --no-verify`,** typed by a human or emitted by an agent. Git
  offers no way for a hook to refuse this.
None of this is a security boundary. It is a guardrail against plausible
mistakes — an agent committing to `main` because that is where it happened to
be — and it is built for a hall where the person running it wants the guardrail.
It will not stop a determined process running as your user.

## Delivery events

`deliver` (apply), `feature rebase`, `feature integrate`, `cleanup`, `feature close` and
`feature delete` record delivery events into the hall memory database. A merge observed by
`cleanup` or `integrate` is recorded as `delivery.merged`.

- The `deliver` preview records nothing. It does see a merged pull request, but only to
  refuse with `deliver.pr_already_merged`; the merge is recorded by `cleanup` or `integrate`.
- `feature rename` and `feature status` record nothing.
- The `cleanup` preview records a merge it observes. It records it once, because the event
  id derives from the pull request.
- `cleanup` records the merged pull request of the root feature only, not of its descendants.
- `integrate` that closes the child also records `delivery.closed` under the same attempt as its
  `delivery.integrated` events.
- The `rebased` event also carries `base_source`, where the rebase base came from.
- A `rebased` event for a conflict left in progress (`feature rebase --keep-conflicts`, or a
  `--continue` that stops again) has `conflicted: true` and no `sha_after`, since HEAD is
  detached mid-rebase. A `--continue` that finishes records the new HEAD as `sha_after` and
  the branch's tip before the rebase as `sha_before`. `--abort` records nothing.
- In `feature rebase --json`, a repo left in progress adds `in_progress: true` and
  `conflicted_files`; both are omitted otherwise, and the `conflicted` status is unchanged.
- A failed write prints `ivar: memory.delivery_event_not_recorded: <reason>` on stderr and
  the command still succeeds with its exit code unchanged.
- `deliver` drains the capture spool before it reads the memory review. A failed drain
  warns `deliver.memory_drain_failed` and the gate reads what is stored.
- `cleanup` drains it the same way. A failed drain warns `cleanup.memory_drain_failed` and
  the cleanup reads what is stored.
- The memory review is part of the preview fingerprint. A review recorded after the
  preview reads as drift.
- `--skip-memory-review "<reason>"` records `memory.review_skipped` once the apply
  succeeds. A failed write prints `ivar: memory.event_not_recorded: <reason>` and the
  delivery goes on.
- `--no-plan "<reason>"` records `delivery.plan_skipped` once every blocker other than the
  plan gate is cleared, before anything is pushed or landed, so the record exists even if the
  push then fails. It applies only to a feature with no `requirements.md`, `analysis.md` or
  `plan.md`, checked live at apply. A failed write prints
  `ivar: memory.delivery_event_not_recorded: <reason>` and the delivery goes on.
