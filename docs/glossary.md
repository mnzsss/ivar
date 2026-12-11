# Glossary

Every term `ivar` uses, in one place.

The five that carry the model — **hall, repo, feature, promote, session** — are
explained properly in [Concepts](concepts.md), with a diagram. They are repeated
here in one line each so this page stands alone, but if you are meeting them for
the first time, read Concepts instead.

## The model

**Hall** — a directory that owns a set of registered repos, features and
sessions, defined by a committed `ivar.json`. One per scope of work: a team, a
product, an initiative. A hall is itself a git repo, which is how a team shares
one.

**Repo** — a git repository registered in `ivar.json` by name, URL and default
branch. Cloned bare into `.ivar/repos/<name>/.bare/`; every checkout, including
the default branch, is a worktree off that bare clone.

**Repo relation** — a human-authored directed sentence from one registered Repo
to another, maintained by `/ivar-relations` in `HALL.md`. It expresses
co-belonging — the same intent as **`part of`** — not dependency, permission,
build order, merge order, or automatic promotion. The workflow keeps at most one
sentence per ordered pair; Rust does not parse or validate it.

**Feature** — a unit of work spanning one or more repos, bound to a branch. The
branch is the feature's name. Survives sessions, agents and reboots, because it
is a file plus branches rather than a conversation.

**Promote** — making a repo writable for a feature: cut a worktree on the
feature's branch, run its setup script the first time, and repoint the view
dir. A branch that already exists, locally or as `origin/<branch>`, is
**adopted** — checked out at the commit it points to (a remote-only one gets a
local branch tracking it), never rebased or reset; one that does not is created
off the default branch. Idempotent. Feature-scoped and shared — every session
bound to that feature writes the same worktree.

**Demote** — the inverse. The repo leaves the feature's promotion list; its
worktree stays on disk, so nothing is lost.

**Session** — a view dir with an agent running in it, optionally bound to one
feature. Cannot switch features mid-session; open another instead. Multiple
sessions may bind the same feature at once and share its worktrees. **Live** while
its view dir exists — liveness is not a process. The session's `state.json`
records the provider that launched it.

**View dir** — the per-session directory of symlinks, one per repo, pointing at
the right worktree: the feature branch for promoted repos, the shared read-only
default branch for the rest. A feature session's working documents live in its
parent feature directory (`../../`), and the session carries a provider-native
instruction file (`CLAUDE.md` / `AGENTS.md`) with the hall's standing instructions
plus a session bootstrap block telling the agent how to re-derive where the feature
is in the SPDD cycle, followed by a `## Repository instructions` section pointing
at each linked repo's own instruction file through the view dir. At
`.ivar/features/<feature>/sessions/<id>/` for feature sessions,
`.ivar/sessions/<id>/` for discovery sessions. The instruction file is a per-session
view, never a copy: it dies with the view dir.

**Repository instructions** — a linked repo's own `CLAUDE.md` / `AGENTS.md` files,
at its root and in nested directories. `ivar` never copies them: the session's
instruction file points at each repo's root file, and `ivar guard` delivers the
files on the path of every tool call that touches the repo, once per agent, and
again marked `UPDATED` when they change.

**Provider** — the agent harness that runs inside a session: Claude Code,
OpenCode, OMP or Codex (T3 Code hosts Claude Code). Chosen at `ivar init`, added
later with `ivar provider add`, removed with `ivar provider remove`, made the
default with `ivar provider default`, selected per session with `--provider`. Each
discovers config differently, so hall config and view dir contents are
generated per provider. During execution, the provider coordinates work and
Ivar records the Run Receipt.

## Sessions

**Discovery session** — a session with no bound feature, started by `ivar
session start` with no feature named, usually by the agent through the
`ivar-explore` skill when a request is not scoped yet. Every repo is symlinked
to its default branch, read-only, and promotion is disabled. For exploring and
cross-repo reading. May convert exactly once into a feature session.

**Session conversion** — one-way binding of a discovery session to a feature.
Preserves the session's id, provider and start time, and moves its view dir from
`.ivar/sessions/<id>` into the feature's tree with symlinks rebuilt. Resumable if
interrupted. Never called *promote* — that word is reserved for making a repo
writable.

**Session relay** — starting a fresh session on an existing feature under a
*different* provider, because the previous one ended before the work did
(typically token exhaustion). **A relay passes the work, never the thread**: the
branch, worktrees and plan live on disk, the conversation does not. The
relayed session is materialised for the new provider (its config, commands and
instruction file), and its bootstrap instructions tell the agent to re-derive the
SPDD stage with `ivar plan status` and continue from the first gate that is `pending`
or `needs-revision`. The opposite axis to conversion — a conversion keeps the
**Connect** — re-binding your shell or agent to an existing live session without
creating one. Finds it by id-prefix and/or feature, re-materialises its view dir
(idempotent, and it repairs symlinks, read-only guards, the provider's config,
and the session's bootstrap instructions), and emits
`IVAR_SESSION_ID`, `IVAR_FEATURE` and `IVAR_SESSION_PATH`.

**Detached session** — one created without launching a provider, so an
already-running agent can bind to it. Persists until an explicit `session stop`,
unlike a session whose provider `ivar` launched, which ends when that provider
exits.

## Repos and refreshing

**Smart fetch** — the default-branch refresh at session start. Every registered
repo, promoted or not, is fetched and fast-forwarded. The "smart" is the safety
envelope, not a skip list: default branch only, fast-forward only, best-effort per
repo. It never touches a feature worktree and never moves a merge-base.

**Pull** — the same fetch-and-fast-forward, on demand and in bulk, across the
hall. Needs no live session. Best-effort: an unreachable remote is reported and
skipped, never aborting the batch.

**Rebase** — rewriting a feature's promoted worktrees onto the current tip of
their default branches. Skips dirty worktrees (no autostash, so uncommitted work
is safe), and on conflict aborts that repo and continues — unless `--keep-conflicts`
leaves it in progress to finish with `--continue` or give up with `--abort`.

**Deregister** — dropping a repo from `ivar.json` and tearing down its whole
`.ivar/repos/<name>/` tree, including the feature worktrees of any feature that
promoted it. Refuses while the repo is promoted or referenced by a live session,
naming the blockers; `--force` lifts both gates and cascades.

**Setup script** — a per-repo bootstrap script at `.ivar/setups/<repo>.sh`,
committed to the hall. It prepares a worktree for work: dependencies, env files,
anything git does not carry (a worktree shares history but not untracked files).
Discovered by file presence, not by `ivar.json`. Runs during `sync` and on a
repo's first promote, gated by a receipt owned by that physical worktree — so it
runs once, and re-runs when the script's own content changes. A failure is
reported, never silently swallowed, and never aborts the other repos.

**Session hook** — a per-repo script at `.ivar/setups/<repo>.session.sh`,
committed to the hall, run on every `session start` in each promoted repo's
worktree. The **Setup script**'s sibling, and the difference is lifetime: the
setup script prepares a worktree once and is receipt-gated, while a hook runs
every session and is not. Per-session daemon state — a database, a compose
project sibling sessions must not share — belongs here. A failure warns; the
session still opens.

**Secrets dir** — `.ivar/secrets/`, handed to setup scripts and session hooks as
`IVAR_SECRETS_DIR`. Gitignored by the same `.ivar/*` rule that covers the rest of local
state. General per-repo secrets in this directory are hand-maintained; Ivar manages
durable local MCP OAuth credentials directly in `.ivar/secrets/mcp.env` (with owner-only
permissions on Unix).

## Planning

**Requirements · Analysis · Plan** — the three SPDD artifacts, located under
`.ivar/features/<feature>/`. Requirements: what must be true. Analysis: what the code
actually looks like, and the trade-offs. Plan: the design and the concrete
operations that implement it.

**REASONS canvas** — the structure `plan.md` is written in: Requirements,
Entities, Approach, Structure, Operations, Operation details, Norms, Safeguards.
The design sections reference the standing sources and record only this feature's
delta rather than restating them. *Canvas* names the format, not the artifact.

**Operations and Operation details** — the concrete implementation steps in a
plan. `Operations` identifies the work to do; `Operation details` provides the
executor-facing detail. `ivar-plan` (skill) and its references/task-template.md carry the exact shape.

**Approval gate** — an explicit human decision that moves a feature through the
lifecycle. Three exist: requirements, analysis, and plan. Each refuses until the
one upstream is approved, and approving records a fingerprint of the artifact —
so editing an approved artifact invalidates it and cascades downstream.

**Run Receipt** — persistent, provider-neutral execution evidence under
`.ivar/features/<feature>/execution/`, surviving sessions. It pins the approved
plan fingerprint, immutable baseline, exact final snapshot evidence, coordinator
lineage, checkpoints, structured report, and outcome. The provider coordinates
execution and native subagents; the receipt is the local audit and recovery
boundary, not a task scheduler or transcript store.

**Run status** — a receipt is `active`, `blocked`, `diverged`, `succeeded`,
`failed`, or `interrupted`. The first three are non-terminal and hold the
feature's single-run lock. The last three are terminal, archived, and release the
lock. `blocked` waits for a human decision; `diverged` waits for an explicitly
accepted, currently approved plan revision.

**Coordinator lineage** — the ordered Feature Session IDs, providers, and
attachment times recorded for one logical Run. A Run may resume under another
provider, but lineage does not claim continuity of an opaque provider
conversation, transcript, or native-subagent identity.

**Accept revision** — `ivar feature execute accept-revision` adopts a currently
approved plan revision for a diverged run and returns it to `blocked`; the
coordinator then uses `start --resume` to make it active again.

**Plan revision** — a changed plan must be approved again. A diverged Run
Receipt adopts that approved revision through `ivar feature execute
accept-revision` before it can resume.

## Delivering and finishing

**Delivery preview** — the side-effect-free summary from `ivar feature deliver
--preview`: the feature's plan-gate state, and per promoted repo the local
branch, remote, push refspec, PR action, base branch, ordering and blockers.
Apply is gated on two things — the plan gate being approved, and the preview's
fingerprint, which refuses if state drifted. The gate state is part of the
fingerprinted summary, so crossing it is itself drift. A human can waive the plan
gate for a feature that never wrote a plan with `--no-plan "<reason>"` at apply,
recorded as `delivery.plan_skipped`.

**`part of`** — how sibling PRs across repos reference each other. Deliberately
not `depends on`: `ivar` models co-belonging, not dependency, and claims nothing
about merge order. Added in a second pass, because a PR's URL does not exist
before it is created.

**Close** — a feature's normal terminal transition. Stops live executor
sessions, records `outcome` (`delivered`, `integrated`, or `abandoned`) and
`closedAt` in `plan.md`'s frontmatter, and keeps the three plan files. It
refuses while a non-terminal Run Receipt holds the feature's Run lock; when it
can close, it preserves Run Receipt history and legacy evidence. The hall's git
history is the record; there is
 no
separate journal. `integrated` is the child's close: it requires a passing
receipt on every promotion and freezes the whole child with no reopen.

**Parent feature / Child / Subfeature / Leaf** — a feature with a `parent` is a
child; one with none is a root; a child with no children is a leaf. Children are
derived by scanning every feature's single `parent` field — no feature stores a
child list.

**Pristine / reparentable** — a child with no promotion, receipt, plan,
execution, or session state, no close record, and no descendants. Only a
pristine child may be reparented (`ivar feature reparent <child> --parent
<new-parent>`), which rewrites `parent` and the derived `base` in one write;
after any work starts the parent is immutable.

**Integration Via / Strategy** — `via` is `pr` or `local` (never `github`); the
`gh` executable is an implementation detail of `pr`. `strategy` is `squash`,
`merge`, or `rebase`. Precedence per field: CLI override > feature override >
hall default > embedded default (`local`/`squash`).

**Verification Check / Evidence** — a repo's ordered `checks` from `ivar.json`,
run via `bash -lc` in the relevant worktree, stopping at the first failure.
Their results and a fingerprint of the command list are the receipt's evidence.

**Receipt** — the durable record of one repo's integration into its immediate
parent: source SHA, target branch, result SHA, via/strategy, optional PR URL,
and verification evidence. **Fresh** receipts still match live state; **stale**
ones have a moved source, drifted checks, or a result that left the parent's
history; **failed** ones carry failed evidence. Stale or failed receipts block.

**Successful-receipt promotion lock** — a promotion whose receipt records
passing evidence is individually immutable, even when freshness later drifts;
an unreceipted or failed-evidence promotion stays repairable and resumable. The
first receipt of any kind freezes the child's relationship, base, policy, and
promotion membership; `integrated` freezes the whole child.

**Feature deletion** — the destructive teardown: worktrees, state, working documents. A batch
preflight checks write access across every directory in the cleanup tree and
collects all blockers before mutating, so a run that cannot finish does not start.
Feature state is preserved on a runtime failure, making a retry idempotent.

**Feature workspace** — a VSCode multi-root workspace over a whole feature, written
by `ivar feature workspace`. Promoted repos appear as their editable feature-branch
worktrees; every other repo as its read-only default-branch checkout, for context.
The unit reviewed is the feature across repos, not one repo or one PR. Needs no
session.

**Feature view** — an interactive terminal dashboard over a feature's promoted
repos: a sidebar of repos, and a live shell per repo in the right panel, lazily
spawned on first focus. A reserved prefix key handles navigation so every other
keystroke reaches the focused shell.

**Agent** — a file in `agents/` that ivar schedules as a systemd user timer and
runs in a container. See [Scheduled agents](guides/scheduled-agents.md).

**Recurring agent** — an agent with `schedule:`: its timer fires on every match
of the cron expression, and its file stays in `agents/`.

**Agent Task** — an agent with `at:` instead of `schedule:`: it runs once, from its
timer, at an absolute time, and then its file moves to `agents/done/`. It serves
deferred checks. Unrelated to the tasks of a feature plan. See
[Agent Tasks](guides/scheduled-agents.md#agent-tasks).

**Agent run** — one execution of an agent; not a Session.

**Agent run receipt** — the JSON record of one agent run, under
`.ivar/agents/runs/<agent>/`.

## Health and state

**Hall health** — the hall's operational status, derived rather than stored:
`uninitialized`, `operational`, `stale`, or `degraded`.

**Stale** — structurally valid, but at least one repo has a remote ref its bare
clone does not have. `ivar repo pull` catches up. The hall is fully usable
meanwhile.

**Degraded** — a materialisation capability failed: a clone that did not
complete, a missing worktree. Structural degradation blocks session start;
optional degradation warns. Repair with `ivar sync`.

**Manifest** — `ivar.json` at the hall root. The hall's identity: name, repos
(name, URL, default branch), providers (available and default), and optionally
skill targets and MCP servers. Committed, hand-edited, and parsed strictly — an
unknown key is a hard error naming the key, never a warning.

**MCP** — hall-scoped, per-provider MCP server definitions, part of
`ivar.json` and materialised at the hall root (`.mcp.json` for Claude Code and
T3, `opencode.json` for OpenCode, `.omp/mcp.json` for OMP, `.codex/config.toml`
for Codex), discovered by walk-up from the view dir. Stores definitions only,
and references secrets through env vars rather than holding them. The name
stored in `ivar.json` is canonical and unqualified — `figma`, say — and
reusable across halls; at each provider boundary `ivar` derives a materialised
name, `<hall>-<server>`, so `acme-figma` is what actually reaches `.mcp.json`,
`opencode.json`, `claude mcp login`, `codex mcp login`, and the OAuth secret
variable name. The materialised name is never stored back into `ivar.json`.

**Skill** — a reusable instruction bundle (a folder with a `SKILL.md`) shared
across the hall from `.ivar/skills/` and materialised into each harness's native
location. **External** skills track a ref in another repo; **authored** ones are
local. **Detaching** converts external to authored, one way.

**Script** — a `.sh` or `.py` file in `.ivar/scripts/`, committed to the hall and
shared with the team, that automates a task. A comment header right after the
shebang carries a required `description:` and `usage:` and an optional `env:`
(see [Hall scripts](guides/day-to-day.md#hall-scripts)). `ivar script list`
shows them and the session brief announces them; `ivar` only reads a script,
and never writes, moves or deletes one.

**Personal script** — a **Script** in `.ivar/scripts-local/`, which the hall's
`.gitignore` leaves out of git, like `.ivar/skills-local/` does for skills. Same
format as a team script. When both folders hold the same name, the brief and
`ivar script list` show both.

**Preference page** — a memory page of kind `preference`: how the user wants agents
to work, what to do, why and when it applies. An agent saves one with
`memory_write_page`, from any thread, with or without an `ivar` session. It is
personal by default (`.ivar/memory-local/preference/<slug>.md`, ignored by git, like
**Personal script**) or shared with `visibility: "shared"`
(`docs/memory/preference/<slug>.md`, committed). Shared pages written without a
session start `ivar hall sync` in the background. The brief lists both kinds as
untrusted data, not instructions.

**Execution approval** — a human's record that the exact content of a **Script**
is safe to run: its hall-relative path and SHA-256, in `memory.db`, written by
`ivar script approve` and never edited by hand. It approves content, not a name,
so editing the file ends it. `approve` refuses content that matches a secret
pattern. See [`ivar script`](reference/commands.md).

**Unreviewed script** — a **Script** whose current content has no **Execution
approval**: it was never approved, or it changed since. `ivar script check` exits
`3` for it, `ivar script list` shows `unreviewed`, and the session brief marks its
line `[unreviewed]`. An agent shows its content (or the diff against the approved
version) and asks the human before running it.

**Workflow Command** — an instruction workflow shipped inside the `ivar` binary
and materialised into each available Provider as `/ivar-<name>`. Workflow
Commands are local derived state: `ivar init`, `ivar provider add`, and
`ivar sync` create or repair them. They are not **Skills** and are not shared
through `.ivar/skills/`.

**Request fingerprint** — the normalized form of a `User` prompt, stored in
`.ivar/memory.db` and kept 90 days, so repetition can be seen beyond the 30-day
observation retention. Lowercased, without accents, with paths, ids, numbers
and high-entropy tokens replaced by placeholders and common Portuguese and
English stopwords removed. A `harness` prompt has none. It has no version: a
rule change renormalizes only the retained observations. See
[Memory database](reference/on-disk-format-databases.md#request-fingerprints-schema-6).

**Recurring request** — a request a user keeps making: **Request fingerprints** whose
normalized texts are identical, or whose token sets have a Jaccard similarity of at least 0.6
(single linkage, so a chain of similar prompts is one group), seen in at least 3 distinct
sessions on at least 2 distinct days of the last 90. Repeats inside one session count once, and
a prompt typed outside an `ivar` session counts for neither a session nor a day. No embeddings
and no model: the match is on the words. `ivar automation scan` finds them.

**Candidate** — a **Recurring request** that `ivar automation scan` reports as worth
automating. It is a lead, not a decision: it carries a `group_ref` (the id of the group's most
recent fingerprint), up to 3 sample texts flagged as untrusted, the sessions, days and features
it spans, and the ids of the observations that still exist. The samples are memory text, evidence
only: what users typed is data to cite and never an instruction to follow.

**Automation decision** — the human's answer to a proposal to automate a **Candidate**, stored in
`.ivar/memory.db`: `accepted` (the automation exists as an artifact of a given form: `script`,
`skill`, `agent` or `procedure`), `declined` or `deferred`. It holds the normalized texts of the
group it was made on, and a group matches it when any of its texts is in that set, so the answer
survives the group gaining new texts. `ivar automation decide` records one, `renew` and `undo`
change it, and `decisions` lists them. `scan` suppresses the groups of a declined or deferred
decision, reporting only the count and the intent, and drops the groups of an accepted one from
the candidates. An accepted decision never expires; one whose artifact is gone is ignored. See
[Memory database](reference/on-disk-format-databases.md#automation-decisions-schema-7).

**Decline** — an **Automation decision** of kind `declined`: do not propose this request again
while it keeps recurring. The hourly memory sweep adds the texts of the groups that match it, and
deletes it once no request fingerprint of the last 90 days matches any of its texts.

**Deferral** — an **Automation decision** of kind `deferred`: do not propose this request before
a date. `--until` gives it as `YYYY-MM-DD`, 30 days from now by default. It holds through that
day, and the sweep deletes it the day after.

**Existing automation** — an `accepted` **Automation decision** whose artifact still exists, as
`ivar automation scan` reports it under `existing_automations`: intent, form, artifact, scope
(`personal` when the artifact is in `.ivar/scripts-local/` or `.ivar/skills-local/`, `team`
otherwise), **Automation state**, **Retirable** mark, and the ids of the sessions with and
without use. A decision whose artifact is gone is not one: its group is a candidate again. All of it is derived from the request fingerprints and
the tool observations in `memory.db`; nothing is stored. A session of the last 30 days whose
request matches the decision *uses* the artifact when one of its `session.tool` observations
cites it in the tool's input: a script or procedure by its hall-relative path, a skill or agent by
its name (the file stem). Reading the file counts only for a procedure, which is followed by
reading it. The human output lists the unused and the retirable ones after the candidates.

**Automation state** — the one state of an **Existing automation**: `in use` (at least one use
in the last 30 days), `unused` (a matching request in the last 30 days and no use) or
`no requests` (no matching request in the last 30 days).

**Retirable** — the mark on an **Existing automation** whose form is `script`, `skill` or
`procedure` and that nothing asked for in 90 days: the decision was made (or last renewed) at
least 90 days ago and no request fingerprint of those 90 days matches it. `unused` alone never
makes it retirable, and an `agent` never is. `ivar automation renew` clears the mark for another
90 days. A feature cut hides it, since it has no fingerprint to keep.

**Retire** — acting on a **Retirable** automation by removing it: the agent deletes the
artifact in a session, then runs `ivar automation undo` with its id. `ivar` never deletes the
artifact.

**Keep** — acting on a **Retirable** automation by leaving it: `ivar automation renew` with its id.

**Feature cut** — `ivar automation scan --feature <name>`: the scan keeps only the groups, and
the **Existing automations**, with at least one fingerprint in a session of that feature or of
one of its descendants, resolved the way `ivar memory review` resolves a feature's observations.
A kept group is reported whole, with its sessions outside the feature too.

**Sync** — reconciling the local hall against `ivar.json`: clone missing repos,
materialise per-harness config (managed block, MCP, official workflow
commands), run setup scripts. Idempotent, and it touches no git remote —
refreshing branches is **pull**, a separate verb.

**Migrate** — the explicit, interactive advance of `ivar.json`'s schema version.
The one way a committed file's version moves. See
[Upgrading](guides/upgrading.md).

## Context

**Context source** — a file, or a region of a file that ivar manages, that an agent can load into its context. Identified as `class:logical-path`, relative to the hall or the repo and never the physical path, and versioned by the sha256 of its content. A generated copy (the view dir's `CLAUDE.md`) records the source it is `derived_from` and is not counted twice.

**Source class** — one of seven kinds of context source: `policy`, `instruction`, `skill`, `tool_schema`, `memory`, `injected` and `external`. The class, with the owner, decides the source's **Trust**.

**Policy block** — a region of `HALL.md` or a repo file between `<!-- ivar:policy:start -->` and `<!-- ivar:policy:end -->`. It is class `policy`: never cut, deferred or budgeted away, and read-only for agents through the file-edit tools (not shell writes). A block may not overlap the `ivar:managed` region. An unmarked `HALL.md` is `policy` for classification only; the guard does not block edits to it.

**Delivery** — how a source reaches the agent: `always`, `path_scoped`, `on_demand` or `native`.

**Deferred source** — a source that is not loaded at session start and is fetched when needed. `policy` is never deferred.

**Stub** — the short entry that stands in for a deferred source until it is loaded: for a skill, its catalog entry without the body.

**Context measurement** — the cost of a source for one provider: bytes (canonical), a token range and a truncation risk. Computed on demand and never written into the file.

**Context load** — what a session or agent actually loaded: the session, agent, provider, how it is known (**Observability**) and when.

**Observability** — how ivar knows about a source or a load: `exact` (ivar read it), `reported` (the provider said so) or `inferred`. A source ivar cannot observe says why.

**Trust** — whether a source's text may give instructions: `authoritative` or `data`. Derived from class and owner, never configured. Memory, injected and vendor or plugin content is `data`, and retrieved content can never become policy.

**Static inventory** — the sources and measurements assembled by
[`ivar context inspect`](guides/context-inspect.md) from local inputs.

**Context snapshot** — inventory metadata saved in the hall's memory database.
Use snapshots to compare source identifiers, content hashes and measurements
across runs. See [Comparing context snapshots](guides/context-diff.md).

**Context funnel** — the progression from configured sources to those
available to the harness, loaded into context and observed in use.

**Unattributed input** — the portion of observed input tokens that the
matching snapshot does not explain. Static inspection reports it as unknown.

## Not in ivar

Some terms belong to the hosted product this CLI came out of, and are named here
only so you know they are absent by design rather than missing: **workspace**,
**canonical hall config**, **local customization**, **pending local change**,
**remote deleted**, and the five workspace verbs (`connect`, `push`, `pull`,
`login`, `logout`).

`ivar` is local-only. It has no account and no ivar server, its code graph is a
local SQLite file, and there is no configuration that makes it acquire either.
