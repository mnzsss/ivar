# Portable harness profile v1

A linked global Git clone stores the portable profile in
`profile/manifest.json` at the root of the revision. The UTF-8 manifest is
limited to 64 KiB.

```json
{
  "version": 1,
  "instructions": ["common", "claude", "codex"],
  "skills": ["example-skill"],
  "settings": {"claude": {"model": "sonnet"}, "codex": {"model": "gpt-6.2-sol"}},
  "session_start": ["claude", "codex"]
}
```

Omitted collections are empty. Each instruction label names its Markdown file
under `profile/`. Each SessionStart label names
`profile/hooks/<label>-session-start.sh`. The selected files are regular UTF-8
Git blobs of at most 128 KiB each. Common and Claude instructions reject
active Markdown file imports. Codex instructions reject Ivar's stand-alone
file import directive. The only supported setting is a literal `model` string
per provider. SessionStart scripts must pass static POSIX shell validation.

Skills are stored in the existing `skills/<id>/` trees. A selected tree may use
regular files, executable files, directories and confined relative symlinks.
Each symlink must resolve entirely inside its own skill in the pinned Git
revision. Each tree is limited to 512 MiB, counting at least 4096 bytes per
entry below the skill root. Link resolution examines at most 1,048,576 target
components per skill and reuses previously resolved targets. Existing pinned
GitHub skill pointers keep their format.

[Profile import](commands/profile.md#ivar-profile-import) previews the selected
assets and the changes it proposes to commit. The prompt files are
`CLAUDE.md` and `AGENTS.md` under the effective provider roots. A preview
fingerprint binds the Git revision and the selected local content. The confirmed
import writes a local Git revision. Publishing the revision is a separate Git
operation. Executable approval is local to activation and is outside the
portable format.

During confirmation, `~/.ivar/global/profile/journal/current.json` records the
branch, base commit, and reviewed commit before the editable checkout changes.
If confirmation is interrupted, `ivar profile recover` finishes the local
import when the branch, index, and affected paths match the recorded
transaction. Recovery preserves the journal and reports a conflict if it finds
unexpected changes.
