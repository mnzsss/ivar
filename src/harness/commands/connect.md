---
description: Attach to a feature's session, creating one when none is free, and work inside it.
argument-hint: <feature-name>
---

# Connect

You are executing `/ivar-connect`. **Run step 1 verbatim, before any other
command.** Do not list sessions or inspect `.ivar/` first, and do not run
`ivar session connect` with no arguments — it has nothing to search with and
refuses.

## Steps

1. Run exactly this, substituting nothing but the feature name:

   ```bash
   ivar session connect --feature $ARGUMENTS --create --json
   ```

   `--create` attaches to the feature's most recent session that no agent is
   running in, and starts a fresh one when every candidate is busy or none
   exist. So this command always ends with you inside a session. `ivar session
   start` and `ivar session stop` belong to ivar's own lifecycle; you never
   call them.

   When `$ARGUMENTS` is empty, ask which feature to connect to — never guess.

2. Read the three binding keys out of the JSON:

   ```
   IVAR_SESSION_ID=<uuid>
   IVAR_FEATURE=<feature>
   IVAR_SESSION_PATH=<absolute-view-dir>
   ```

   Do not execute any export statements: the agent session environment is
   already injected, and `ivar session env` resolves it.

   When the JSON carries `promoted`, those repos were just promoted because
   the approved plan lists them in `repos:`. A `connect.promote_failed` or
   `connect.no_repos_declared` warning names the `ivar feature promote`
   command to run; run it before editing that repo.

3. Work inside `IVAR_SESSION_PATH` from here on.

   > **IMPORTANT FOR AI AGENTS:** your bash tool does NOT persist `cd` across
   > turns. Use absolute paths under `$IVAR_SESSION_PATH` in every bash call.
   > OpenCode, omp and Codex also accept a `workdir` parameter; Claude Code's Bash
   > tool has none.

4. Discover promoted repos with `ivar feature status "$IVAR_FEATURE"`.

5. Emit this block as your response — replace the placeholders with real
   values:

   ```
   ## Session guard

   Connected to session <id> on feature <feature>.
   Session path: $IVAR_SESSION_PATH

   **Promoted repos (editable):** <list of promoted repo names>
   **Read-only repos (do NOT edit or load context from):** <list of read-only repo names>

    All file operations must use absolute paths under $IVAR_SESSION_PATH. Repos are
   mounted directly at the view dir's root (`$IVAR_SESSION_PATH/<repo>/`); working
   documents live two levels up at `$IVAR_SESSION_PATH/../../` (`requirements.md`,
   `analysis.md`, `plan.md`, `tasks/`).
   Never read or write files outside the session path and feature directory.
   When reading files from read-only repos, prefer to search only in promoted repos first.
   ```

6. Prefer the session directory's `CLAUDE.md` / `AGENTS.md` over hall-root
   files — it carries the hall's standing instructions plus the session
   bootstrap block.
7. **T3 Code.** `ivar session start --provider t3` and `ivar session connect
   <session>` open the session as a thread in the hall's T3 project, whose
   working directory is the hall root. In that thread, or in any thread whose
   working directory is outside `$IVAR_SESSION_PATH`, continue in the current
   thread. Write with absolute paths under `$IVAR_SESSION_PATH`: the write guard
   resolves the session from the target path. A path relative to the hall's
   working directory is denied. Never create a project or open a new thread from
   `/ivar-connect`. `ivar session connect` run inside a T3 thread opens no other
   thread, and `--no-open` does the same from anywhere.

## Continuing the feature's work

Working documents live at `$IVAR_SESSION_PATH/../../`. At the start of every
conversation, re-derive where the feature is in the SPDD cycle:

1. Run `ivar plan status ../../plan.md`.
2. Read the plan artifacts that exist under `../../`.
3. Continue from the first approval gate that is `pending` or
   `needs-revision`.

## Troubleshooting

- **`session.not_found` naming discovery sessions.** A session started without
  a feature lives under `.ivar/sessions/` and a `--feature` search cannot see
  it — but it may already hold this feature's work. Bind it with
  `ivar session convert <session-id>` rather than starting a second
  session. Ask the user which one to convert; do not pick for them.
- **Connect re-materialises the view dir** on every run, repairing whatever
  drifted or predates the current `ivar`: repo symlinks, read-only guards, the
  provider's config dir and commands, and the
  session's bootstrap instructions. Running it again is safe and cheap.
- **Each session reconnects under the provider that opened it.** One relayed to
  OpenCode comes back as an OpenCode session, not as the hall's default.
