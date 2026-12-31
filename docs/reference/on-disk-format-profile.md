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
fingerprint binds the Git revision and the selected local content. A prompt file
that holds an installed profile block is refused with
`profile.instructions_installed`. The confirmed
import writes a local Git revision. Publishing the revision is a separate Git
operation. Executable approval is local to activation and is outside the
portable format.

During confirmation, `~/.ivar/global/profile/journal/current.json` records the
branch, base commit, and reviewed commit before the editable checkout changes.
If confirmation is interrupted, `ivar profile recover` finishes the local
import when the branch, index, and affected paths match the recorded
transaction. Recovery preserves the journal and reports a conflict if it finds
unexpected changes.

## Restoration preview

[`ivar profile preview <ref>`](commands/profile.md#ivar-profile-preview) plans
the restoration of a local commit for Claude Code and Codex.
[`ivar profile rollback`](commands/profile.md#ivar-profile-rollback) plans the
reversal of the last activation. Neither writes a native file, checks out,
fetches or runs anything. A commit fetched into the linked clone is enough, for
example `ivar profile preview FETCH_HEAD`. On a new machine, link the clone
with `ivar init -g --origin <url>` and use `git fetch` in it. `ivar skill sync
-g` installs remote skills, so do not run it before reviewing the profile.

| Value | Claude Code | Codex |
| --- | --- | --- |
| Instructions | `CLAUDE.md` | `AGENTS.md` |
| Model | `model` in `settings.json` | `model` in `config.toml` |
| SessionStart | `settings.json` | `hooks.json` |
| Skills | `~/.claude/skills/<id>` | `~/.agents/skills/<id>` |

The first three rows are under `CLAUDE_CONFIG_DIR` or `~/.claude`, and under
`CODEX_HOME` or `~/.codex`. Skills and the SessionStart script are to be served
from `~/.ivar/global/profile/snapshots/<commit>/`.

A plan rewrites only what it manages. In a JSON document, as in the TOML and
Markdown ones, the other values keep their order and formatting.

The instructions are one block between `<!-- ivar:profile:start -->` and
`<!-- ivar:profile:end -->`, common first. A plan has a conflict, and no
fingerprint, when the markers are not a single pair on their own lines outside
code, or when the change would alter which imports are active. Other conflicts
include a value the profile did not install, a managed value edited since, a
linked destination, a second handler running the profile script and a Codex
`AGENTS.override.md`. A matching value, or none, can be adopted. A skill link
made by the global skills is adopted when its content matches the revision.

When an apply installs the block in a file whose whole text is what the block
would hold, trailing line breaks aside, the block takes the place of that text,
so the instructions are not loaded twice. The preview reports the instructions
as `update`, with the old text in `before`. A file with any other text keeps it,
and the block goes after it. A rollback, or an apply that no longer selects
instructions, puts the replaced text back. Its preview reports the instructions
as `update`, with the whole file it writes in `after`.

The repository is identified as `origin-sha256:<digest>`, the SHA-256 of its
only local `remote.origin.url` without credentials.

## Local state

Everything below is under `~/.ivar/global/profile/`, is never versioned and may
hold local secrets.

A preview with an applicable plan writes `previews/<fingerprint>.json`, readable
by its owner only:

```json
{"schema": 1, "fingerprint": "<64 hex>", "operation": "apply", "request": {"revision": "<commit>"}}
```

A rollback has `"operation": "rollback"` and a `null` revision.

`active.json` names the active installation. `active` is `null` when there is
none.

```json
{"schema": 1, "transaction_id": "<id>", "active": {"repo_identity": "origin-sha256:<hex>", "oid": "<commit>", "receipt_id": "<uuid v4>"}}
```

`receipts/<receipt_id>/receipt.json` records one activation:

```json
{
  "schema": 1,
  "receipt_id": "<uuid v4>",
  "repo_identity": "origin-sha256:<hex>",
  "oid": "<commit>",
  "prior_receipt_id": null,
  "operation": "apply",
  "targets": [
    {
      "provider": "claude",
      "kind": "model",
      "skill_id": null,
      "path": "/home/me/.claude/settings.json",
      "before": {"kind": "missing"},
      "after": {"kind": "file", "sha256": "<hex>"},
      "file_before": {"kind": "missing"},
      "file_after": {"kind": "file", "sha256": "<hex>"}
    }
  ]
}
```

`provider` is `claude` or `codex`. `kind` is `instructions`, `model`,
`session_start` or `skill`, and only a skill has a `skill_id`. `before` and
`after` are the managed value: the whole instruction block, the model string, or
the handler's group holding only that handler, as compact JSON with sorted keys.
`file_before` and `file_after` are the whole destination. A skill uses `link`,
with a `target`, or `missing`. The bytes of a `file` are in
`receipts/<receipt_id>/images/<index>/<field>`, where `<index>` is the position
in `targets`. An image must be a regular file with mode `0600`.
Targets are ordered by path, provider, kind and skill, and targets sharing a
path have the same file images. Paths compare one component at a time, so
`.claude/skills/one` comes before `.claude-work/settings.json`.

Removing an instruction block follows `prior_receipt_id` back to the receipt
that first added it, to take out the blank line or the file it created, or to
put back the text it replaced. Those receipts must be kept.

In the receipt of a replacement, `before` is `missing` and `file_before` holds
the replaced text.

A present pointer, receipt or image that cannot be verified is a conflict, never
a first adoption. While `journal/current.json` exists, no plan is applicable.

## Activation and recovery

An activation journal uses schema 1 with `transaction_id`, `old_active`,
`receipt_id` and `targets`. The transaction ID is a canonical lowercase UUID
v4. The old pointer is recorded in full, or as `null` if absent. The receipt
ID names the new receipt during apply or the reverted receipt during
rollback. Targets are ordered by canonical destination path. Each target
has `path`, `preimage` and `postimage` using the receipt descriptor types.
File bytes are stored with mode `0600` at
`journal/<transaction_id>/<index>/preimage` or `postimage`.

The atomic replacement of `active.json` commits the transaction. Reverting
the first activation writes a pointer with the rollback transaction ID and
`active: null`. Its transaction ID still participates in future fingerprints.
Previously approved snapshots and historical receipts are retained. A snapshot
is reused only while it matches its revision. Entries named `.DS_Store` or
`__pycache__` are never copied into it and never count as a difference.

The existing import journal has no schema field. Recovery dispatches by that
field. In JSON output, `commit` identifies a recovered import and
`activation` reports `committed`, `reverted` or `null`.

Follow the [restore and recovery guide](../guides/global-harness-profile.md)
to apply or roll back a reviewed fingerprint.
