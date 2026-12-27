# Restore a personal harness profile

Use a terminal outside an Ivar agent session. Link the global clone with
`ivar init -g --origin <url>` and fetch the desired revision into it. A local
commit, branch or fetched ref works offline. Pinned GitHub skills need a
verified cached download or access to fetch that pinned commit.

Run `ivar profile preview <ref>` and review the proposed changes for Claude
Code and Codex. Pass its fingerprint to `ivar profile apply <fingerprint>`.
Ivar checks the current files again under the global lock. If the preview is
stale, review a fresh preview. Changes that enable executable content require
interactive confirmation. Review the displayed revision, paths, hashes and
SessionStart script before answering. JSON output and CI cannot confirm
executable changes.

Run `ivar profile rollback` to preview reversal of the last activation. Pass
that operation's fingerprint to `ivar profile rollback <fingerprint>`. A
previous activation becomes active again, or the machine returns to an
unenrolled state. Unrelated settings and independent hook handlers stay in
place. If a managed value has changed since activation, resolve the conflict
before applying the rollback. A rollback that restores a GitHub skill also
needs its verified local download to check the retained snapshot.

## Interrupted operations

Run `ivar profile recover` and request a fresh preview afterward. When
activation committed, recovery cleans up its journal. Otherwise it restores
destinations that still match their planned values. A destination that
matches neither recorded value is reported with its path. Restore it to either
recorded value and repeat recovery. Recovery of an activation requires a
terminal outside an Ivar agent session.

Legacy global skill mutators pause while a profile is active. On Linux,
sessions started with an active profile or pending journal can write to the
global clone through the sandbox, while profile state and global skill
projections remain protected. Use an ordinary terminal for profile import in
this state. Sessions already open keep the write access they received at start
until they close.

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
