# On-disk layout

Part of the [architecture overview](../../ARCHITECTURE.md).

## On-disk layout

One dotdir, one manifest, one name everywhere.

```
<hall>/
  ivar.json               the manifest. Committed — it is the identity file and
                          must be visible in review.
  HALL.md                 the canonical standing instructions. Committed, and
                          the sole editable source; the managed block is the
                          only part `ivar` owns.
  CLAUDE.md AGENTS.md     provider root aliases. Committed relative symlinks
                          to `HALL.md` — never sources, never edit targets.
  .ivar/                  everything the tool manages
    state.json            local hall state (gitignored)
    hall-sync.lock        held while `ivar hall sync` commits and pushes (gitignored)
    hall-sync.log         output of the sync a SessionEnd hook starts (gitignored)
    locks/repos/<name>.lock  held around every fetch into a repo's bare clone and
                          the default branch's fast-forward; records holder pid,
                          process start, subcommand and timestamp (gitignored)
    repos/<name>/.bare/   the bare clone; every checkout is a worktree off it
    repos/<name>/<branch>/
    features/<name>/      promotion records, execution/run.json, the run's model
                          override (execution/workflow-override.json), immutable
                          receipt and legacy-evidence archives, session view dirs,
                          remote.json (the snapshot and branch tips this machine
                          last pushed or pulled; never committed)
    sessions/<uuid>/      discovery session view dirs
    secrets/              your secret files, agents.env, mcp.env, mcp-clients/,
                          mcp-tokens/ (gitignored)
    setups/<repo>.sh      per-repo setup scripts
    setups/<repo>.session.sh  per-repo session hooks
    skills/               hall-scoped skills (committed)
    skills-local/         personal skills (gitignored)
    skills-staging/       where a skill from GitHub is put together (gitignored)
    scripts/              hall scripts the team shares (committed)
    scripts-local/        personal hall scripts (gitignored)
  agents/<name>.md        committed scheduled agents: recurring (`schedule:`) or
                          Agent Tasks (`at:`).
  agents/done/            committed concluded Agent Tasks, `<name>.<at>.md`.
                          Never read as agents.
  .claude/ .opencode/     harness-dictated, and the TARGET of symlinks, not the source
  .claude/commands/ivar-*.md   derived workflow commands (gitignored)
  .opencode/commands/ivar-*.md derived workflow commands (gitignored)
  .claude/skills/              derived shipped skills (gitignored); hall skills only in session view dirs
  .opencode/skills/            derived shipped skills (gitignored)
```

A feature-session view dir is a real directory at
`<hall>/.ivar/features/<feature>/sessions/<uuid>/` containing: one symlink per
registered repo (feature worktree if promoted, read-only default otherwise), a
real harness config dir for the session's own provider (`.claude/` or
`.opencode/`, with `commands/` symlinked back to the hall), and the provider's
instruction file (`CLAUDE.md` / `AGENTS.md`) **derived from the canonical
`HALL.md`** — the session bootstrap block followed by the hall's standing
instructions, or the canonical content alone for a discovery session. Working
documents live two levels above the view dir at `.ivar/features/<feature>/`
(`../../` relative to the session), and the instruction file is a per-session
view, never a copy — it dies with the view dir. Every view dir receives the
instruction file, whether or not it is feature-bound, and the file never comes
from the root alias.

A feature's portable files also travel outside every branch, on
`refs/ivar/features/<name>` of the hall's remote, so the hall's `main` never
holds them ([ADR-0013](../adr/0013-feature-snapshots-travel-on-a-hall-ref.md)).
Global skills live outside every hall in `~/.ivar/global/`; see the [on-disk format](../reference/on-disk-format-global.md) and [ADR-0020](../adr/0020-global-skills-in-a-git-folder-of-the-person.md).

`agents/` is hand-edited, and `ivar` does not write to it, with one explicit
exception: when a `succeeded` run concludes an Agent Task, `ivar` moves that task's
file from `agents/<name>.md` to `agents/done/`, under a name that never overwrites
an existing file. Nothing else under `agents/` is created, edited or deleted by
the binary (`ivar agent notify telegram setup` edits only the `notify:` line of
agents you choose).

Two traps, both learned the hard way:

- `.gitignore` must be `.ivar/*` plus `!.ivar/skills/`, `!.ivar/setups/` and
  `!.ivar/scripts/`, never `.ivar/`. All three of those children are committed —
  the skills a team shares, the setup script each repo carries and the scripts the
  team keeps. `scripts-local/` and `skills-local/` stay ignored by `.ivar/*`. Git does
  not re-include a child of an excluded directory, and the failure is silent.
- **No legacy manifest-name fallback.** The manifest has already been renamed once.
  A fresh implementation should not be born carrying compatibility debt it never
  had.
