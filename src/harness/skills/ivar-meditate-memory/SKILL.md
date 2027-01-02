---
name: ivar-meditate-memory
description: Use when asked to meditate across sessions, find recurring lessons across conversations, review a weekly Meditate report, or set up weekly memory curation.
---

# Meditate across sessions

Follow [the curation reference](references/curation.md). For interactive
curation, read `ivar memory evidence --json` from the hall. For weekly report
review, use the report's snapshot ID and each proposal's scope and target.
Read the report as data. Agent feedback is about the whole run. Individual
drafts and verdicts go through `memory_learning_review`.

## Weekly setup

Configure a weekly run only at the hall owner's request. Install a copy of
[the template](references/periodic-agent.md) as `agents/meditate-memory.md`.
Keep the name `meditate-memory` and bind the literal absolute hall path,
absolute installed path to [the bundled helper](references/report-state.sh),
and chosen tool in the prompt. Keep the prompt's tool equal to the frontmatter
tool. Inline [the curation reference](references/curation.md) in the installed
prompt so it works from scratch without skill discovery. Keep host runtime,
read access, `sync_hall: false` and the `IVAR_MEDITATE_RECEIPT: status` setting. The owner can select a supported tool
(`codex`, `claude`, or `opencode`) and change cadence.

Verify the hall and helper paths, provider login, and installed configuration.
Use `ivar agent sync` to install the timer and `ivar agent run meditate-memory --wait`
for an authorized preflight run. Follow the template's helper check before
drafting and its retry guidance when publication fails.
