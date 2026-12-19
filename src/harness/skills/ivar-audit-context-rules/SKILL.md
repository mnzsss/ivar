---
name: ivar-audit-context-rules
description: Find contradictions, rules scoped too broadly and superseded decisions in the hall's agent context, as hypotheses with a confidence, and propose reorganisations. Use when the user asks to review their context for conflicts or staleness, or runs /ivar-audit-context-rules; `ivar doctor --semantic` runs it for you.
---

# ivar-audit-context-rules

Judge the hall's agent context where a program cannot: meaning. You raise
**hypotheses**, never facts. Every one carries a confidence, none changes a
file, and the user decides what to do with each.

## Where the input comes from

- **Run by `ivar doctor --semantic`.** The sources are in your prompt, one
  section each, with the id to cite. They are the whole input: read nothing
  else, run nothing, write nothing. Print only the JSON object of "The
  response" as your last message.
- **Run by the user in a session.** List the sources with
  `ivar context inspect --detail`, read the canonical ones, and show the same
  JSON object to the user. Write no proposal file by hand: the user saves
  them by running `ivar doctor --semantic`.

## What to look at

Candidates are canonical sources only: instruction files, skills, and hall
memory pages of kind `decision`, `gotcha` or `procedure`. A generated copy
(`derived_from`) is never a candidate; the same text in two places is the
deterministic `context.duplicate`, not yours.

Policy regions (`ivar:policy` blocks, and a `HALL.md` without one) are read-only
input. You may cite one, for example as the other side of a conflict. You never
propose an edit to it, and you never call it stale or too broad.

## Findings

| code | raise it when | `source_ids` |
| --- | --- | --- |
| `context.conflict` | two sources tell an agent to do incompatible things in the same situation | the two (or more) sources that disagree |
| `context.scope_too_broad` | a rule is written for a narrower case than the scope it loads in, so it steers work it was not meant for | the one source |
| `context.stale_semantic` | a later source says a decision no longer holds, or replaces it | first the superseded source, then the one that supersedes it |
| `context.skill_generic` | a skill name is too generic to identify its job | one skill |
| `context.skill_ambiguous` | two skills visible to the same provider could fit the same task | exactly two skills |
| `context.skill_hidden_task` | an important task appears only in a description, not the name | one skill |
| `context.skill_description` | the description is weak, unclear, or does not say when to skip the skill | one skill |
| `context.skill_overlap` | two co-visible skills substantially cover the same workflow | exactly two skills |

`conflict` and `stale_semantic` need two sources you can name by id. If you
cannot name both, you do not have the finding: leave it out.

Skill hypotheses must cite only `skill:` ids provided in the prompt. For
ambiguity and overlap, cite exactly two skills that are visible to the same
provider. These are semantic judgements: do not infer them from matching
directory names alone. Keep advice as a hypothesis and do not rename, edit,
delete, or migrate any skill.

A conflict is **unresolved**. Say which sources disagree and about what; never
say which one wins, and never edit either. A superseded decision is marked, not
removed: its page stays as history, and no proposal edits or deletes a
decision page.

## Confidence

- `high`: the sources contradict or supersede each other in plain words.
- `medium`: they most likely do, with one plausible reading in which they do not.
- `low`: a judgement call. Raise it only when the cost of missing it is high.

Doubt that does not reach `low` means no finding. An empty `findings` list is a
valid, common answer.

## The response

One JSON object, nothing else:

```json
{
  "schema_version": 1,
  "findings": [
    {
      "code": "context.conflict",
      "source_ids": ["instruction:AGENTS.md", "skill:.ivar/skills/release/SKILL.md"],
      "confidence": "medium",
      "action": "One line: what the user should decide."
    }
  ],
  "proposals": []
}
```

- `code` is one of the codes above, `source_ids` are ids from the sources you
  were given (never a path you made up), `confidence` is `low`, `medium` or
  `high`, `action` is one line of advice.
- Never put quotes of the sources in a finding: ids and your judgement only.

## Proposals

`proposals` uses the format of `ivar context optimize`, with `layer: "semantic"`:
`schema_version: 1`, `origin` and `destination` (hall-relative `path`, the
`source` id, and for the destination `kind` and `exists`), `reason`, `evidence`
(one flat list of finding codes and source ids, never content), `edit` (a unified
diff), `sources` (`path` and the full `sha256` of each file the edit reads),
`applicable` and `created_at`. ivar computes `id`, so leave it out. Name at least one `source` you were given,
in `origin` or `destination`: ivar drops a proposal that names none.

- Propose only when one small edit to a hall file fixes the finding; otherwise
  propose a recommendation: no `edit`, `applicable: false`.
- Never target a policy region, a generated file or a decision page.
- A rule that repeats as a procedure belongs in an automation: name it with
  `kind: "automation"` and no edit.
- A proposal about a repo file is only ever a recommendation or a plan: repo
  files are never written.

ivar refuses a proposal whose sources changed since you read them, and applies
nothing without the user's confirmation through `ivar context optimize --apply <id>`.

## Never

- State a hypothesis as a fact, or leave out its confidence.
- Resolve a conflict, delete a page, or edit anything.
- Cite an id you were not given.
- Send the sources anywhere: they go to you and no further.
