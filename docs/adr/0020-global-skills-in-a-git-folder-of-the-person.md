# ADR-0020 — Global skills in a git folder of the person

- **Status:** accepted
- **Date:** 2026-12-22
- **Amended by:** [ADR-0022](0022-global-instructions-live-beside-the-global-skills.md)

## Context

Hall skills arrive through a session. Skills belonging to a person had no place in ivar, so the person copied them by hand between folders, agents and machines.

## Decisions

- Keep global skills in `~/.ivar/global/`, outside every hall, and expose them through commands with `-g`. The person can connect `repo/` to any git repository; ivar needs no server.
- Put links in each agent's skills folder. Their destination tells ivar which links it owns, so it needs no separate installed-skills list to keep correct.
- Pin each pointer to a commit. Every machine then gets the same version, and an update is a reviewable change.
- Keep a hash beside downloaded content. If content no longer matches, it was edited and is neither replaced nor deleted.
- Let only `ivar skill sync -g` exchange with the repository. Agents read files git changes, so the histories are joined separately, the result arrives in one step, and a conflict changes nothing.
- Do not ask git to detect renamed files. Two pointers are nearly alike, and it could treat one removed pointer as another's new name.
- Let an agent in a session run every command with `-g` and edit skills the person wrote.

## Accepted risks

- A session can write throughout `~/.ivar/global/`, including git files, and throughout each chosen agent's skills folder, including files the person put there by hand. `ivar guard` limits file tools to `~/.ivar/global/repo/skills/`; shell commands remain within the sandbox's broader write grants. A git hook left in `~/.ivar/global/repo/.git/hooks/` runs outside the sandbox at the person's next `ivar skill sync -g`. A command left in `.git/config`, such as `core.fsmonitor`, can run at the next `ivar skill status` in any hall. This is the risk of trusting a promoted repository.
- Anyone who can push to the connected repository can change skills that arrive at the next sync.
- A downloaded skill edited on a machine remains in use until its owner decides what to do with it.
- `ivar guard` limits structured file tools, not shell commands.

## Amends

[ADR-0006](0006-kernel-write-boundary.md)'s list of paths that the sandbox explicitly grants for writes.
