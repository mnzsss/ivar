# Restore a personal harness profile

Use a terminal outside an Ivar agent session. Link the global clone with
`ivar init -g --origin <url>` and fetch the desired revision into it. A local
commit, branch or fetched ref works offline. Pinned GitHub skills need a
verified cached download or access to fetch that pinned commit.

Run `ivar profile preview <ref>` and review the proposed changes for Claude
Code and Codex. Pass its fingerprint to `ivar profile apply <fingerprint>`.
Ivar checks the current files again under the global lock. If the preview is
stale, review a fresh preview. Changes that enable executable content require
interactive confirmation: a SessionStart script, and every skill that is
installed or put back. A skill can run commands from its `SKILL.md` or from a
script with no executable bit, so Ivar asks for all of them, once per
operation. Review the displayed revision, paths, hashes of every skill file
and SessionStart script before answering. JSON output and CI cannot confirm
these changes.

Run `ivar profile rollback` to preview reversal of the last activation. Pass
that operation's fingerprint to `ivar profile rollback <fingerprint>`. A
previous activation becomes active again, or the machine returns to an
unenrolled state. Unrelated settings and independent hook handlers stay in
place. If a managed value has changed since activation, resolve the conflict
before applying the rollback. A rollback that restores a GitHub skill also
needs its verified local download to check the retained snapshot.

A rollback puts back the skill links that were there before the profile. When
such a skill has since left the clone, its link leads nowhere until the skill
is back or `ivar skill sync -g` removes the link.

Installed skills are links to a snapshot of the revision. Files that Finder or
Python leave there (`.DS_Store`, `__pycache__`) do not count. Any other change
in a snapshot blocks returning to its revision, and the refusal names the
path. Move a file the skill wrote out of the snapshot and try again.

## Change an active profile

`ivar profile import --include instructions` refuses an instruction file that
holds the block of an active profile, because the block would be versioned
inside itself. Run `ivar profile rollback`, which keeps the text outside the
block, then import, preview and apply again. You can also edit
`profile/*.md` in the global clone, commit, and apply that revision.

Activating again does not duplicate the instructions. When the whole file is
what the profile installs, as on the machine it was imported from, the block
takes the place of the text and rollback brings the text back.

## Global instructions and profiles

An agent's instruction file takes either the
[global instructions](global-skills.md#global-instructions) or the
instructions of a profile, not both.

While an active profile has installed instructions in an agent's file, that
file belongs to the profile until `ivar profile rollback`. The global
instructions are not linked there, and `ivar skill sync -g` says so.

When the global instructions were linked first, the file is ivar's link to
`~/.ivar/global/repo/instructions/AGENTS.md`. `ivar profile preview` reports a
conflict for a profile with instructions, and
`ivar profile import --include instructions` refuses, so that neither writes
through the link or takes it for a file of yours. This applies to
`~/.claude/CLAUDE.md` and `~/.codex/AGENTS.md`, or the same files in
`CLAUDE_CONFIG_DIR` and `CODEX_HOME`. To use the profile there, do one of
these:

* Delete or rename `instructions/AGENTS.md` and run `ivar skill sync -g`. This
  removes the link from every agent, and the change reaches your other
  machines with the next sync of the global repository.
* Leave the agent out on this machine with `ivar init -g --provider <id>`, naming
  every agent you keep. The agent also loses its global skill links.

Then preview or import again.

## Interrupted operations

Run `ivar profile recover` and request a fresh preview afterward. When
activation committed, recovery cleans up its journal. Otherwise it restores
destinations that still match their planned values. A destination that
matches neither recorded value is reported with its path. Restore it to either
recorded value and repeat recovery. Recovery of an activation requires a
terminal outside an Ivar agent session.

Global skill commands that write pause when the active profile manages skills,
when its state cannot be verified, or when profile recovery is pending. On
Linux, sessions started in those conditions can write to the global clone
through the sandbox. With a verified profile that manages no skills, sessions
also get write access to the chosen agents' skill folders. Profile state and
managed non-skill settings stay protected. Use an ordinary terminal for profile
import while a profile is active or recovery is pending. Sessions already open
keep the write access they received at start until they close.

## Verify with the native harnesses

Use an isolated home on each macOS or Linux machine with authorized Claude
Code and Codex installations. Review a test revision containing instructions,
one skill and a harmless POSIX SessionStart script that writes an event marker.
Preview and apply the revision from an ordinary terminal. Open a fresh session
in each harness, verify the intended instructions and skill are visible, and
check for one marker per SessionStart event. Keep an independent handler in
the native config and verify that it still runs. Preview and confirm rollback,
then verify the managed changes are gone and the independent handler remains.

See the [portable manifest and local state format](../reference/on-disk-format-profile.md)
for selected assets, supported settings and receipt fields.
