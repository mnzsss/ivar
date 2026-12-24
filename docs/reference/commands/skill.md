<!-- Generated from clap by tests/static_checks/docs_reference.rs. Do not edit by hand: run
     `IVAR_UPDATE_DOCS=1 cargo test --test static_checks`. -->

# `ivar skill`

Manage skills


## `ivar skill list`

List the skills in the hall's shared skills directory, and the global ones

| flag | value | default | description |
| --- | --- | --- | --- |
| `--global` / `-g` |  |  | Act on the global skills instead of a hall's: yours, in every folder of this machine |


## `ivar skill create`

Scaffold a SKILL.md and refresh open sessions according to their profiles. Name the task so an agent can identify it from the name alone. Describe when to select the skill. Write the steps and checks in the body.

| argument | required | description |
| --- | --- | --- |
| `id` | yes | The skill's id — one path segment, unique across both skills roots |

| flag | value | default | description |
| --- | --- | --- | --- |
| `--description` | `<DESCRIPTION>` |  | When to use the skill and when to skip it |
| `--hall` |  |  | Create it in the hall's committed skills directory, shared with everyone who clones the hall. Without this it stays personal to you |
| `--global` / `-g` |  |  | Act on the global skills instead of a hall's: yours, in every folder of this machine |


## `ivar skill add`

Install an external skill from a git repo

| argument | required | description |
| --- | --- | --- |
| `repo` | yes | The skill source: owner/repo, https://github.com/owner/repo, or https://github.com/owner/repo/tree/<ref>/<path> |

| flag | value | default | description |
| --- | --- | --- | --- |
| `--path` | `<PATH>` |  | A sub-path inside the repo: one skill's folder, or a folder of skills |
| `--ref` | `<REF>` |  | A git ref (branch, tag, or sha) to pin the skill to |
| `--category` | `<NAME>` |  | Install only the skills in this category; repeat for several. A repo that groups its skills in categories asks when this is omitted, and fails when nobody can be asked |
| `--repos` | `<REPO>` |  | Scope every installed skill to this repo of the hall; repeat for several. Without it the skills are hall-wide |
| `--hall` |  |  | Install into the hall's committed skills directory, shared with everyone who clones the hall. Without this it stays personal to you |
| `--global` / `-g` |  |  | Act on the global skills instead of a hall's: yours, in every folder of this machine |


## `ivar skill update`

Update external skills to their tracked ref

| argument | required | description |
| --- | --- | --- |
| `skills` | no | Which external skills to update; updates all when omitted |

| flag | value | default | description |
| --- | --- | --- | --- |
| `--global` / `-g` |  |  | Act on the global skills instead of a hall's: yours, in every folder of this machine |


## `ivar skill remove`

Remove a skill from the hall's shared skills directory

| argument | required | description |
| --- | --- | --- |
| `skill` | yes | The skill's id to remove |

| flag | value | default | description |
| --- | --- | --- | --- |
| `--global` / `-g` |  |  | Act on the global skills instead of a hall's: yours, in every folder of this machine |


## `ivar skill detach`

Convert an external skill into an authored (local) skill

| argument | required | description |
| --- | --- | --- |
| `skill` | yes | The external skill's id to convert into an authored skill |

| flag | value | default | description |
| --- | --- | --- | --- |
| `--global` / `-g` |  |  | Act on the global skills instead of a hall's: yours, in every folder of this machine |


## `ivar skill enable`

Turn a skill back on, so sessions carry it again

| argument | required | description |
| --- | --- | --- |
| `skill` | yes | The skill's id, from either skills root |

| flag | value | default | description |
| --- | --- | --- | --- |
| `--global` / `-g` |  |  | Act on the global skills instead of a hall's: yours, in every folder of this machine |


## `ivar skill disable`

Turn a skill off without deleting it: sessions no longer carry it, and any hall-root link ivar recorded for it is removed, until it is enabled again. The choice is personal (`.ivar/skills-local/disabled.json`)

| argument | required | description |
| --- | --- | --- |
| `skill` | yes | The skill's id, from either skills root |

| flag | value | default | description |
| --- | --- | --- | --- |
| `--global` / `-g` |  |  | Act on the global skills instead of a hall's: yours, in every folder of this machine |


## `ivar skill sync`

Reconcile the hall-root skill links. By default the root holds none: hall skills reach a session through its own view dir, so the links an earlier ivar created are removed. With `skills.expose_at_root: true` in `ivar.json`, every enabled hall skill is linked in the root skill dir of each configured provider that has one (`.claude/skills`, `.agents/skills`), so a thread opened at the root without a session sees it. ivar never overwrites a path it did not create: a link that already points at the skill is adopted, anything else is reported as `skill.sync.root_conflict`. The links are excluded in `.git/info/exclude` and never committed. When something changed, `.ivar/skills/state.json` is committed as `chore(skills): Sync hall skills`, then every other pending hall change as `chore(hall): Sync pending hall changes`, and the branch is pushed; `.ivar/skills-local/` is never committed. `auto_commit: false` in `ivar.json` turns all of that off and `auto_push: false` only the push. A hall sync that cannot finish is a warning and never changes the exit code. With `-g`, exchange the global skills with the repository linked by `ivar init -g --origin <url>` instead

| flag | value | default | description |
| --- | --- | --- | --- |
| `--global` / `-g` |  |  | Act on the global skills instead of a hall's: yours, in every folder of this machine |


## `ivar skill status`

Show skill installation state — which are external, authored, or stale

| flag | value | default | description |
| --- | --- | --- | --- |
| `--global` / `-g` |  |  | Act on the global skills instead of a hall's: yours, in every folder of this machine |


## `ivar skill doctor`

Health diagnostics for skills: find broken links, missing refs, and suggest fix_actions. A hand-made hall-root link into `.ivar/skills` is reported as `skill.root_link_unmanaged`: it exposes the skill to every profile. With `skills.expose_at_root` on, the links ivar manages are not reported, and a missing one is `skill.root_link_missing`. The problems of the global skills are listed too, after the hall's

| flag | value | default | description |
| --- | --- | --- | --- |
| `--global` / `-g` |  |  | Act on the global skills instead of a hall's: yours, in every folder of this machine |

