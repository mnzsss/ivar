# Skills

A **skill** is a reusable instruction bundle — a folder with a `SKILL.md` — that
the harnesses in your hall can discover. `ivar` keeps the hall's skills in one
place and delivers them to each session, in the native location its harness expects.

The point is that the skills live in the hall's git history, so the team shares
them by cloning, and nothing hosted is required.
Skills that belong to you and also apply outside a hall are [global skills](global-skills.md).

## Where they live

Skills live in one of two roots:

```
<hall>/.ivar/skills/          committed — shared across the team
<hall>/.ivar/skills-local/    personal — gitignored
```

A session carries both roots in the skill directory of its own view dir, for
the provider it runs, filtered by its context profile
(`skills` in the profile). The hall root carries none of them:

```
<view>/.claude/skills/…     claude-code
<view>/.agents/skills/…     codex
<view>/.opencode/skills/…   opencode
<view>/.omp/skills/…        omp
```

A harness reads the skill directories of the hall root, a parent of the
session, whatever profile the session has, so a root link would make a profile's
exclusion filter nothing. The links are written when the session starts, before
the harness launches, so the first session after a clone has its skills with no
`ivar skill sync`. Outside a session, an agent opened at the hall root gets no
hall skills (the shipped `ivar-*` skills stay), unless the hall opts in to
[exposing them at the root](#exposing-skills-at-the-hall-root). Hiding a skill is visibility,
not permission: the guard stays the enforcement point. Your user-level skills,
including global skills, and plugin skills are never filtered.

`.ivar/skills/` is **committed**, along with `.ivar/setups/` — the hall's
`.gitignore` ignores derived harness targets `.claude/skills/`,
`.opencode/skills/`, `.omp/skills/` and `.agents/skills/`, and includes `.ivar/*` plus `!.ivar/skills/`, `!.ivar/setups/` and `!.ivar/scripts/` for
exactly this reason. Everything else under `.ivar/` is derived and ignored.

## Links an earlier ivar left at the hall root

Earlier versions linked hall skills at the hall root. `ivar skill sync` (and
`ivar sync`) now removes every link recorded in `.ivar/skills/state.json` or
`.ivar/skills-local/state.json`, whatever the provider, and its entry leaves
the state file. Only what ivar created goes: a path that is no longer the link
ivar made, and any skill dir ivar never recorded, stays where it is. Running it
again changes nothing. When cleanup leaves a dropped provider's `skills/`
directory empty, ivar removes that directory and nothing above it. `ivar skill
doctor` reports a leftover link as `skill.root_link_stale`, fixed by `ivar
skill sync`.

A link made by hand from a hall-root skill dir (for example `.claude/skills/x` to
`.ivar/skills/x`) is not ivar's, so it stays. A harness reads the root's skill dirs
whatever a session's profile says, so such a link exposes the skill to every profile;
`ivar skill doctor` reports it as `skill.root_link_unmanaged`. Remove the link: the
skill reaches a session through its view dir.

## Exposing skills at the hall root

By default the hall root carries no hall skill, so a thread opened there without
`ivar session start` sees none. A hall that prefers that to profile filtering
can opt in, in `ivar.json` (version 7):

```json
{ "skills": { "expose_at_root": true } }
```

Every enabled hall-wide skill from `.ivar/skills/` and `.ivar/skills-local/`
then has a link in the root skill dir of each configured provider that has one:
`.claude/skills/<id>` (Claude Code and T3) and `.agents/skills/<id>` (Codex).
OpenCode and Omp keep today's rules. A skill scoped with `repos:` is not linked:
the scope does not exist at the root. `ivar sync`, `ivar skill sync`, `create`,
`add`, `remove`, `enable` and `disable` keep the links current; turning the
option off and running `ivar skill sync` removes the ones ivar recorded.

- ivar never overwrites a path it did not create. A link that already points at
  the skill, even a relative one made by hand, is adopted: it is recorded, not
  rewritten. Anything else stays and is reported as `skill.sync.root_conflict`.
- Earlier versions copied a GitHub skill there instead of linking it. A copy that
  equals the skill becomes a link; one that differs stays, reported as
  `skill.sync.root_copy_outdated`, because ivar cannot tell an old copy from one
  you edited. `ivar skill remove` still deletes the copy with the skill.
- The links are absolute and personal to a clone, so they are listed in the
  hall's `.git/info/exclude` and never committed. Each machine makes its own with
  `ivar sync`, because the option is committed.
- A harness reads the root whatever a session's profile says, so a profile's
  `skills` filter does not hide what is exposed there. ivar warns with
  `context.skill_filter_bypassed_at_root` when both are set.
- `ivar skill doctor` does not report the links it manages. A missing one is
  `skill.root_link_missing`, fixed by `ivar skill sync`.

## Open sessions

`ivar skill create`, `add`, `remove`, `enable`, `disable` and `sync` refresh the view
dir of every open session, respecting each session's profile, with no restart. A
session that cannot be refreshed is a `skill.session_not_refreshed` warning (reconnect
it with `ivar session connect <id>`); the command still succeeds. A harness that is
already running may not reload its skill dirs, so reopen the thread to see the change.
Outside a session, at the hall root, a skill does not appear unless
`skills.expose_at_root` is on.

## Authoring one

An agent should be able to identify the task by name, select the skill
by description and follow the instructions in its body.

- **Name** the action and object, such as `prepare-release-notes`. Some
  harnesses show the agent only names and paths before it selects a skill.
- **Describe** when to use it. For example, “Draft release notes from merged
  changes. Skip requests to publish a release.”
- **Write** the inputs, steps, verification and stopping conditions in
  `SKILL.md`. Link any supporting files using paths relative to the skill.

```sh
# Defaults to personal root (.ivar/skills-local/)
ivar skill create my-tool --description "..."

# Publishes to shared root (.ivar/skills/)
ivar skill create team-tool --description "..." --hall
```

Personal is the default because writing to the committed root is a commit 
visible in review and inherited by everyone who clones the hall. 

Commit `.ivar/skills/` and your teammates get it in their next session after a
`git pull`; nothing needs syncing.

## Installing someone else's

`ivar skill add` pulls a skill from a GitHub repo. The source can be a shorthand,
a full URL, or a URL pointing straight at one skill:

```sh
ivar skill add acme/skills
ivar skill add https://github.com/acme/skills
ivar skill add https://github.com/acme/skills/tree/main/skills/rust-review
```

When the target holds more than one skill, `add` lists them and asks which to
install. The list pages to fit your terminal; type to filter it, space to mark a
skill and enter to confirm. Pass `--path` (or the `tree/…/subpath` URL form) to
narrow the target: a skill's folder installs it without prompting, and a folder
of skills lists only the skills under it. Pass `--ref` to pin a branch, tag or sha. As with `create`, the skill
lands in your personal root unless you pass `--hall`.

A skill whose id already exists in either root is skipped, not refused: it leaves the
menu, the rest still install, and the report lists what was skipped.

```sh
ivar skill add acme/skills --path skills/rust-review --ref v2
ivar skill update            # move external skills to their tracked ref
```

An **external** skill tracks a ref in another repo. `ivar skill update` moves it
forward and re-fetches only that skill's folder; nothing moves on its own, so a
skill cannot change under you between two runs of the same command.

To take ownership of one — stop tracking upstream and keep a local copy you can
edit:

```sh
ivar skill detach rust-review
```

That is one-way, and it is the honest way to fork: the skill becomes authored,
and `update` stops touching it.

## Installing by category

A repo that serves several audiences can group its skills in **categories**
(say `rust`, `frontend`, `marketing`), so a newcomer installs only their part.
Declare a category in either place:

```yaml
# in SKILL.md frontmatter: one category, or a list for several
category: rust
category: [rust, cli]
```

```
skills/<category>/<skill>/SKILL.md   # the folder names the one category
```

The frontmatter wins when both exist; without frontmatter the folder gives a
single category. A repo with no categories behaves exactly as described above.

When the repo declares categories, `ivar skill add <url>` asks which to install
(one or several) before listing individual skills, and installs only the skills
in the categories you pick. Skills that declare none are not offered. To skip the
prompt, or in a script, repeat `--category`:

```sh
ivar skill add acme/skills --category rust --category cli
```

With no `--category` and no one to ask, the command fails with
`skill.add.category_required` and lists the categories. A name the repo does
not declare fails with `skill.add.unknown_category`, and its fix lists the
available ones. Passing `--path` narrows the target by folder instead, so the
prompt is skipped (use `--category` with it to filter further).

The chosen categories are recorded on each installed skill as an external
skill, so `ivar skill update` keeps working: it refreshes them and also
installs skills that joined those categories upstream since (an id that already
exists is never overwritten). A skill from these categories that you removed
returns on the next `update`; `ivar skill disable <id>` keeps it away from agents.
`ivar skill status` shows each external skill's categories. `create` and `list`
do not use categories.

## Checking on them

```sh
ivar skill list      # what exists, including global skills
ivar skill status    # which are external, authored, or stale, including global skills
ivar skill doctor    # broken links and refs, including global skills
```

`doctor` returns actionable fixes rather than a diagnosis — each finding carries
the command that resolves it, and whether it is safe to run unattended.

## Turning one off

```sh
ivar skill disable rust-review   # keep it, stop materialising it
ivar skill enable rust-review    # bring it back
```

Disabling removes the skill's provider targets and keeps its folder. The
choice is yours alone: it is recorded in `.ivar/skills-local/disabled.json`,
which never enters git, so the skill stays enabled for your teammates.
Disabling a hall skill does drop its entry from `.ivar/skills/state.json`,
as any `skill sync` rewrites that file; a teammate's next `skill sync`
adopts the target again. `skill list` and `skill status` show `enabled` for each skill.

## Removing

```sh
ivar skill remove rust-review
```

## A note on scope

A hall skill without `repos:` applies to **every repo reached in a session**,
because it materialises at the hall root and harnesses find it by walking up from
the view dir. That is the right scope for "how this team works".

For "how this one repo builds", list the repos in the `SKILL.md` frontmatter:

```yaml
---
name: api-release
description: Cut an api release
repos: [api, web]
---
```

A skill with `repos:` (in `.ivar/skills/` or `.ivar/skills-local/`) is
projected into the skills dir of a feature session only when any listed repo is
promoted by the feature or by an ancestor, and into every discovery session.
A skill without `repos:` is in every session. A repo name that is not in `ivar.json` is a `skill.unknown_repo`
warning in `ivar skill sync` and a problem in `ivar skill doctor`. To have a
skill in every session, leave `repos:` out. A repo skill with the same name as
a scoped hall skill is prefixed `<repo>--<name>`, as for any hall skill.

To scope skills as you install them, pass `--repos` (repeatable) to
`ivar skill add`; every skill that call installs gets those repos:

```bash
ivar skill add owner/skills --path skills/ui --repos api --repos web
```

A `--repos` name that is not in `ivar.json` is refused with
`skill.add.unknown_repo`, and nothing is installed. `ivar skill update` keeps a
skill's local `repos:`: an upstream `SKILL.md` that declares its own `repos:`
never replaces it, and a skill with no local `repos:` stays hall-wide.

## Repo skills in sessions

A repo can ship its own skills in `.omp/skills/`, `.agents/skills/`,
`.claude/skills/` or `.opencode/skills/`. A feature session projects the skills of
the repos it works on — those the feature promotes and those an ancestor
promotes (seen through the parent's worktree) — into its own config dir
(`<view>/.claude/skills/`, `.agents/skills/`, `.omp/skills/`, `.opencode/skills/`), linked through
the session's repo symlink. The other repos stay linked for reading, but their
skills are not projected. A discovery session has no repo in focus and projects
the skills of every repo. Connecting again after promoting a repo projects its
skills and removes the entries ivar created that no longer apply.

- Repo skills never shadow a hall or user skill. On a name clash the repo skill
  is copied in as `<repo>--<name>`, with its frontmatter `name` rewritten.
  Two repos shipping the same name both get the prefix.
- Only sessions see repo skills, and a profile does not filter them: they keep
  their per-feature scoping.
- `ivar skill doctor` lists repo skills that sessions rename
  (`skill.repo_prefixed`) or drop (`skill.repo_skipped`). The prefix is
  informational (`info`): both skills work, and renaming one is optional.
  `skill.repo_skipped` is the error: the repo skill has no usable name.
- ivar records what it put there in `skills/.ivar-repo-skills.json` and removes
  only those entries when a repo stops shipping a skill.

There is no hosted skill sync in `ivar`, and no account. The hall's git repo does
the sharing.

## Shipped skills and workflow commands

Run `ivar sync` after upgrading. It replaces the old shipped directories
on each enabled provider. Update explicit mentions and saved prompts using
the table below. The CLI commands stay the same.

| Previous skill | Current skill |
|---|---|
| `ivar-agent` | `ivar-schedule-agent` |
| `ivar-automate` | `ivar-review-automations` |
| `ivar-checkpoint` | `ivar-save-feature-progress` |
| `ivar-context` | `ivar-audit-context-rules` |
| `ivar-deliver` | `ivar-deliver-feature` |
| `ivar-doctor` | `ivar-diagnose-hall` |
| `ivar-execute` | `ivar-execute-approved-plan` |
| `ivar-explore` | `ivar-investigate-problems-and-scope-changes` |
| `ivar-feedback` | `ivar-record-feedback` |
| `ivar-plan` | `ivar-plan-feature` |
| `ivar-subfeatures` | `ivar-coordinate-subfeatures` |

Use `ivar-schedule-agent` to schedule an agent or an Agent Task. It can also suggest one when you state a deferred check ("look at this again in two days") or a rhythm ("every morning") in the current turn. It proposes the agent as a block with the name, when, what it does, how it runs, its scripts with their approval state, and where it notifies, and writes nothing until you agree; declining or not answering records nothing. Installing the timers (`ivar agent sync`) and the first run (`ivar agent run`) each wait for your go-ahead too. It also removes an agent when you ask: it deletes the file, asks before `ivar agent sync`, tells you to commit, and undoes the agent's `accepted` automation decision if there is one. See [Scheduled agents](scheduled-agents.md#creating-and-removing-agents-with-the-skill).

`ivar-review-automations` drives the recurring-request flow in an interactive session, and only when you ask: for automation proposals, for what you keep repeating, or to review, retire or keep the automations you already have. `/ivar-feature-cleanup` can hand its checkpoint to it. It runs `ivar automation scan`, proposes one automation at a time (a script, a skill, a scheduled agent or a procedure) and records your answer with `ivar automation decide`. A script it writes is approved with `ivar script approve` only after you say yes to the exact file. It ships a reference agent, `references/continuous-detection-agent.md`, that it offers once per session so the scan runs weekly; the agent only reports counts and ids, and creates nothing. See [Day to day](day-to-day.md#automation).

`ivar-configure-models` helps you choose the model for each stage of a feature: planning, implementation and code review. Ask for it during setup or at any time ("use another model to review"). It shows what runs today, offers the models your harness can run, and writes the `workflow` setting only after you agree. See [Choosing a model for each stage](model-routing.md).

`ivar-execute-approved-plan` is distributed as an official shipped skill rather than a prompt command because complex wave execution, subagent dispatch, review barriers, and delivery gates require rich skill instructions and isolation.

`ivar-investigate-problems-and-scope-changes` opens a Discovery Session for a problem, idea, decision or change whose scope is still unclear. A plain question about existing code is answered directly, and the skill does nothing inside a Feature Session.

They are a separate surface with a separate lifecycle:

```
.ivar/skills/<id>/SKILL.md                 committed hall-owned source
<view>/.claude/skills/<id>/...             hall skill, in a session's view dir
<view>/.agents/skills/<id>/...             hall skill, in a Codex session's view dir
.claude/skills/ivar-<id>/...               shipped skill target
.opencode/skills/ivar-<id>/...             shipped skill target
.omp/skills/ivar-<id>/...                  shipped skill target
.agents/skills/ivar-<id>/...               shipped skill target (Codex)
.claude/commands/ivar-<id>.md              derived Ivar workflow command
.opencode/commands/ivar-<id>.md            derived Ivar workflow command
.omp/commands/ivar-<id>.md                 derived Ivar workflow command
```

Shipped skills and workflow commands are embedded in the binary and materialised by
`ivar init`, `ivar provider add`, and `ivar sync`; they are local derived
state, not team-shared files you edit. Do not name a custom command
`/ivar-<something>`: that namespace is reserved for the shipped commands.

A hall skill may be named `ivar-<something>`. In a provider's root skill
directory, ivar removes an `ivar-*` entry only when it neither ships it nor
recorded it as a hall skill link, and it is not a link to that hall skill. If a
release ships a skill with the same name as yours, the shipped one wins at the
root; with `expose_at_root` on, `ivar sync` warns with
`skill.sync.root_conflict`: rename yours. A custom command or skill lives
happily next to the shipped ones and is never touched.

The exception is a provider's skill dir that is itself a link to `.ivar/skills`
or `.ivar/skills-local`. There your skill's folder and the shipped target are the
same path, so ivar neither overwrites nor deletes it: `ivar sync` warns with
`skill.sync.root_conflict` and the shipped skill is not written. This also covers
a shipped copy an earlier version wrote there: delete it and run `ivar sync` to
get the current one.
