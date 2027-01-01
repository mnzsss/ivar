# On-disk format: global skills

This page is part of the [on-disk format](on-disk-format.md) contract. Global skills live in a person's home, not in a hall.

```text
~/.ivar/global/
  repo/skills/<id>/SKILL.md     shared    a skill you wrote, with its other files, or a pointer to GitHub
  repo/instructions/AGENTS.md   shared    the global instructions you write; ivar links to it and syncs it
  downloads/<id>/<commit>/      local     the content a pointer names
  downloads/<id>/<commit>.hash  local     the hash it had when it was downloaded, and its folder in the repository
  settings/config.json          local     the agents and the skills you turned off
  staging/                      local     work in progress, emptied by the next command that changes anything here
  lock                          local     held by a command that changes anything here
```

"Shared" is what `ivar skill sync -g` exchanges. `repo/instructions/AGENTS.md` is exchanged too, unless git ignores it or it cannot be linked (see below); no other file of `repo/instructions/` is. `repo/` is an ordinary folder until `ivar init -g --origin <url>` makes it a git repository. The `.hash` has two lines: `sha256:` followed by 64 hexadecimal digits, then the pointer's `path`. If a downloaded version does not match this record, it was edited; ivar does not replace or delete it.

With no command running, all local files can be deleted except a downloaded version someone edited. The next `ivar skill sync -g` downloads content again and rebuilds links, even without a connected repository. Without `config.json`, Claude Code is the only agent and every skill is enabled. A downloaded version and its `.hash` must be deleted together: without the `.hash`, the content counts as edited.

A sync notes where it started in `repo/.git/ivar-sync-start` and `repo/.git/ivar-sync-index`, which the next sync reads if this one never ends. The commits a stopped sync takes off the branch stay in `refs/ivar/global/unsent` and its reflog, which ivar never sends.

An agent reads skills through links in its folder, such as `~/.claude/skills/<id>`. A link belongs to ivar when it points inside `~/.ivar/global/`; ivar leaves the rest of each folder alone.

Each chosen agent reads the global instructions through a link to `repo/instructions/AGENTS.md`, at `~/.claude/CLAUDE.md`, `~/.codex/AGENTS.md`, `~/.config/opencode/AGENTS.md` or `~/.omp/agent/AGENTS.md`. ivar looks only at that name, and replacing and removing differ:

- While the instructions can be linked, ivar replaces any link there that points inside `~/.ivar/global/`.
- ivar removes only a link whose target is exactly `repo/instructions/AGENTS.md`, so a link you made by hand to another file of the repository never leaves an agent without instructions.

The instructions can be linked when they are a plain file, empty or not, in a plain folder that has no `.git` of its own. While they, or the active harness profile, cannot be read, ivar leaves every link as it is.

An absolute `CLAUDE_CONFIG_DIR` or `CODEX_HOME` adds `CLAUDE.md` or `AGENTS.md` in that folder to the places above, under the same rules.

## `settings/config.json`

If this file is absent, ivar reads the older `~/.ivar/global/config.json` location. The next config change writes to `settings/config.json`.

This is the exact shape when one skill is disabled. `disabled` is absent while every skill is enabled. A key ivar does not know is an error, so a typo is never ignored.

```json
{
  "disabled": [
    "rust-review"
  ],
  "providers": [
    "claude-code",
    "codex"
  ],
  "version": 1
}
```

## A pointer

```text
---
name: rust-review
description: External skill from acme/skills
source:
  repo: acme/skills
  path: skills/rust-review
  ref: HEAD
  sha: "0123456789abcdef0123456789abcdef01234567"
---
```

`path` is the skill folder in the repository, or `.` when it is the repository itself. `ref` is the branch or tag `ivar skill update -g` follows; `HEAD` means the default branch. It can also be a commit, which does not move. A pointer without `sha` works: the next `ivar skill sync -g` installs the current version and records it. `categories`, inside `source`, appears only for a skill installed by category.

A new `sha` leaves the rest of the file unchanged. In a hall, the same `source` block without `sha` sits inside the skill's full `SKILL.md`, because the hall repository stores the content.
