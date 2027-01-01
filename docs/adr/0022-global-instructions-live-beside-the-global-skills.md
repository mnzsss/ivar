# ADR-0022 — Global instructions live beside the global skills

- **Status:** accepted
- **Date:** 2027-01-01

## Context

The instructions a person wants in every project had no place in ivar. Each agent reads them from its own file, so the person copied the text by hand between agents, or linked the files by hand.

## Decisions

- Keep one file, `~/.ivar/global/repo/instructions/AGENTS.md`, beside the global skills. It is not the `AGENTS.md` at the root of the repository, which documents the repository itself.
- Give each chosen agent one link to that file, where it reads its own instructions. The target of the link says whether ivar owns it, so there is no state file.
- Replace and remove by different rules. With instructions to link, any link into `~/.ivar/global/` is replaced. Only a link to exactly this file is removed: people linked their agents by hand to other files of the repository, and removing such a link would leave the agent with no instructions.
- Keep anything else the person put there, and say which agent went without and how to adopt the file.
- A file an active harness profile installed belongs to the profile until it is rolled back.
- `ivar skill sync -g` exchanges that file with the global skills, and no other file outside `skills/`.
- Answer for the instructions in a field of their own. Whoever reads `received`, `sent` and `pending` expects ids of skills there.
- Settle a conflict by choosing a side, with the two commands a skill gets: it is one file, so either version is whole.
- Accept that whoever can push to the linked repository changes what the agents read on every machine, as with the global skills.

## Amends

[ADR-0020](0020-global-skills-in-a-git-folder-of-the-person.md), whose global folder and links now carry instructions as well as skills.
