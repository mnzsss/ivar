---
name: ivar-diagnose-hall
description: Diagnose the hall with `ivar doctor`, list every finding, then fix them one by one. Use when the user asks to check, diagnose or repair the hall, or runs /ivar-diagnose-hall.
---

# ivar-diagnose-hall

Run `ivar doctor`, show what is wrong, then fix it. The findings and the fix
for each come from `ivar`; your job is to apply them safely and prove they are
gone.

## 1. Diagnose

Run from the hall root:

```sh
ivar doctor --json
```

It prints the `ivar.doctor/1` schema. Each item of `findings` has `code`,
`severity` (`error`, `warning` or `info`), `subject`, `message`, `evidence` and
`fix.action`. The meaning and severity of every code is in
`docs/reference/doctor-findings.md` of the `ivar` repository.

Pass `--github` only when the user allows a network call: it asks GitHub
whether orphan branches merged.

## 2. List

Show the user one table, errors first, then warnings, then info:

| severity | code | subject | fix |
| --- | --- | --- | --- |

Group findings that share a code and a fix into one row with a count. If there
are no findings, say the hall is healthy and stop.

## 3. Fix

Work through the list, errors first. For each finding:

1. Read its `fix.action`. When it names an `ivar` command (`ivar sync`,
   `ivar repo pull`, `ivar doctor --fix`), run that command. One `ivar sync`
   often clears many findings at once, so run it once and re-diagnose before
   going on.
2. When the fix asks for a judgement (rename a skill, edit a context file,
   shorten an instruction file), make the smallest edit that satisfies the
   message. Edits inside a mounted repo need a promoted feature worktree; never
   edit `.ivar/repos/<repo>/main`.
3. Leave `info` findings alone unless the user asks for them.

Ask the user before any step that loses data or reaches outside the machine:

- `ivar doctor --fix`, which removes orphan worktrees. Show the worktrees it
  classified safe first.
- Deleting or overwriting a file the user edited (`provider.skill_modified`,
  `provider.command_modified`): ivar reports these because it will not
  overwrite them on its own.
- Pushing, resolving a diverged hall sync (`hall.sync_*`), or anything that
  rewrites history.

If a finding has no clear fix, or a fix fails twice, stop working on it and
report it with the command output. Do not guess.

## 4. Verify

Run `ivar doctor --json` again. Report:

- what you fixed, and how;
- what is left, and why (needs the user, no clear fix, or `info`);
- the exit code: 0 means no `error` finding remains.

If a finding looks like an `ivar` defect rather than a problem in the hall,
record it with the `ivar-record-feedback` skill.
