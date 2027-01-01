# Day to day

The loop: **feature → promote → session → deliver.** Four verbs carry a normal
week; everything else is recovery or hygiene.

Assumes you have a hall — see [Getting started](../getting-started.md).

## Start a feature

```sh
ivar feature create checkout
```

A feature is a name plus a branch, with no repos attached yet. The branch is the
feature's name: `checkout` here, in every repo you promote.

Nothing is cloned or cut at this point. Creating a feature is cheap and
reversible, so create one per unit of work rather than reusing a long-lived
branch.

## Promote the repos you will actually change

```sh
ivar feature promote checkout api
ivar feature promote checkout web
```

Each promote refreshes that repo's default branch, cuts a worktree on the
`checkout` branch off its bare clone, runs the repo's setup script if this is the
first time, and makes it writable.

**Promote only what you will edit.** Everything else stays in the session as
read-only default-branch checkouts — visible for context, unwritable by
accident. Promoting later is a single command, so there is no cost to starting
narrow, and there is a real cost to starting wide.

Re-promoting is a no-op. `ivar feature demote checkout web` reverses it; the
worktree stays on disk, so nothing is lost. Add `--remove-worktree` to drop the
worktree and its local branch too — it refuses while the worktree is dirty, the
branch has commits beyond its base, or the branch is published.

## Work

```sh
ivar session start checkout
```

This materialises the view dir, launches the hall's harness in it, and opens a
TUI. Inside, `repos/api` and `repos/web` are writable worktrees on `checkout`;
every other repo is there, read-only.

The one thing worth internalising: **the session holds no state you would miss.**
The branch, the commits, the plan and the promotion records are on disk and in
git. If the agent dies or the process is killed, you have lost a conversation.

Some variations:

```sh
ivar session start checkout --provider opencode   # a specific harness (claude-code, opencode, omp, codex, t3)
ivar session start checkout --detached            # no harness; view dir persists
ivar session connect --feature checkout           # re-bind after a restart
```

`session connect` prints the bindings to evaluate in your shell, and repairs the
view dir on the way — symlinks, read-only guards, the provider's config, the
projected plan link and the session's instruction file (derived from the
canonical `HALL.md`), all left stale by a promote in another session or by an
older `ivar`:

```sh
eval "$(ivar session connect --feature checkout)"
```

On the `t3` provider, `connect` from a plain terminal also opens a thread in the
hall's T3 project. From inside a T3 thread it opens none and says so, and the
work continues in that thread. `--no-open` opens none from anywhere:

```sh
eval "$(ivar session connect --feature checkout --no-open)"
```

**When a session ends because the model ran out, not because the work did**, relay
it to another provider. The work survives; the conversation does not:

```sh
ivar session relay checkout --provider omp
```

The relayed session is materialised for the **new** provider (OMP's
config and commands — never the old provider's), projects the feature's plan
into its view dir, and derives its instruction file from the hall's canonical
`HALL.md`: the canonical content plus a bootstrap block telling the new agent
to re-derive where the feature is in the SPDD cycle with
`ivar plan status ../../plan.md` and continue from the first gate
that is `pending` or `needs-revision`. Start the provider in that session's
view dir to pick the work back up.

## Report issues and feedback

When an agent encounters a bug, an unexpected guard denial, or tool friction, it can record a structured feedback entry:

```sh
ivar feedback add --title "unexpected guard denial on config" --kind bug --file - << 'EOF'
## Symptom
Guard denied edit to config.json in promoted repo.

## Reproduction
Edit tool called on repos/web/config.json.
EOF
```

List and inspect recorded entries:

```sh
ivar feedback list
ivar feedback show 001-unexpected-guard-denial-on-config --redacted
```

Publish an entry to GitHub issues. In a terminal, `submit` asks for confirmation:

```sh
ivar feedback submit 001-unexpected-guard-denial-on-config
```

Without a terminal, for example from an agent, preview the exact issue first, then publish it with the preview's fingerprint once a human has approved that text:

```sh
ivar feedback submit 001-unexpected-guard-denial-on-config --preview
ivar feedback submit 001-unexpected-guard-denial-on-config --fingerprint <fingerprint>
```

A fingerprint is refused if the entry, its redaction or the repository changed since the preview.

## See where you are

```sh
ivar feature status checkout   # every promoted repo, and its state
ivar feature list             # all features as a tree, and how far each got
ivar status                   # the hall
```

`ivar feature view checkout` opens an interactive dashboard with a live shell per
promoted repo — one terminal each, switched from a sidebar. Useful when you want
to run test suites in three repos side by side.

## Keep up with `main`

```sh
ivar repo pull                # fast-forward every repo's default branch
ivar repo pull --diagnose     # …and, when a branch diverged, show what's on each side
ivar repo pull --resolve      # …and reset branches whose local commits are duplicates upstream
ivar feature rebase checkout              # rebase promoted worktrees onto their base's remote tip
ivar feature rebase checkout --repo api   # …only the `api` repo (repeat --repo for more)
ivar feature rebase checkout --offline    # …onto the local base ref, no network
ivar feature rebase checkout --keep-conflicts  # …and leave a conflicted rebase in progress
ivar feature rebase checkout --continue   # …finish it once the conflicts are resolved and staged
ivar feature rebase checkout --abort      # …or give up and restore the branch
```

`rebase` replays onto the base's remote tip, the same tip `deliver` checks,
so a stale local `main` no longer makes it a no-op. When the remote does not
carry the base (an unpublished parent feature), the local ref is used; when
the remote does not answer, the local ref is used and the report warns. It is
best-effort per repo: a dirty worktree is skipped rather than autostashed,
and a conflict aborts that repo and moves on. By default it will not leave you
half-rebased across five repos.

Use `--onto <branch>` to change the base, for example after a parent feature
was squash-merged. It replays only the commits beyond the old base if that
base still resolves, and falls back to a plain rebase onto the target otherwise.

To resolve a conflict instead of retrying later, pass `--keep-conflicts`. A rebase that
stops is then left in progress in that repo's worktree, the report lists the conflicted
files and the git output, and the other repos carry on. Resolve the files, `git add`
them, and run `ivar feature rebase checkout --continue [--repo api]`; if it stops on a
later commit it reports the new files, and if paths are still unmerged it refuses and
lists them. `--abort` runs `git rebase --abort` and restores the branch. A plain
`feature rebase` skips a worktree in that state with a warning that names these two.
`--keep-conflicts` cannot be combined with `--onto`, because the declared base is
only recorded for repos whose rebase finished.

`repo pull` never rebases or resets a diverged default branch — it reports the
branch as skipped rather than guess. `--diagnose` gives you the local-only and
remote-only commits, so you can tell a branch that simply fell behind from one
with local work that needs reconciling by hand (or that was already re-landed
upstream and is safe to fast-forward). `--resolve` automates that last case: when
every local commit is a duplicate of work already upstream (same patch-id — a
squash, rebase, or cherry-pick), it resets the branch to the remote tip, losing
nothing. It never touches a branch with genuine local work or uncommitted
changes; those are left for you.

## Small changes: skip the artifacts you do not need

Full SPDD is the default, but a gate only exists once its artifact does. A
change with no real design risk — a typo fix, a one-line config change — can
skip Requirements and Analysis and go straight to Plan:

```sh
ivar feature create fix-typo
ivar feature promote fix-typo docs
ivar plan create fix-typo plan       # scaffolds only plan.md
#   ... write .ivar/features/fix-typo/plan.md (or ../../plan.md) ...
ivar plan approve fix-typo plan      # succeeds: no upstream artifact exists to block it
ivar feature deliver fix-typo --preview
ivar feature deliver fix-typo --fingerprint <fingerprint>
```

This only holds while `requirements.md` and `analysis.md` stay unwritten. The
moment either is written, it blocks `plan approve` exactly as it would in full
SPDD, and an already-approved plan gate drops to `needs-revision` so `deliver`
refuses too, until it is approved — the escape is "never written," never
"written and ignored." `ivar plan create fix-typo requirements analysis` is
the upgrade path from here to full SPDD: it writes only the two you are
missing, leaving `plan.md` alone. Reach for the short path only when there is
no real design decision to review; anything riskier earns the full three
artifacts.

A change that wrote no artifact at all is blocked at the plan gate when it is
delivered. The preview names the way out. A human who decides it needs no plan
applies with `--no-plan "<reason>"`:

```sh
ivar feature deliver fix-typo --fingerprint <fingerprint> --no-plan "typo fix"
```

The reason is recorded as `delivery.plan_skipped`. The flag lifts only the plan
gate: it is apply only, not part of the fingerprint, and every other blocker
still refuses. It is refused (`deliver.no_plan_with_artifacts`) when any of
`requirements.md`, `analysis.md` or `plan.md` exists, approved or not — the
escape is "never written," never "written and ignored." Approve that plan with
`ivar plan approve` instead.

## Hall scripts

A hall keeps its repeatable automations as **scripts**: `.ivar/scripts/` is
committed and shared with the team, `.ivar/scripts-local/` is personal and never
enters git. `ivar` never writes, moves, chmods or deletes one; you (or your
agent, in an interactive session) author the files.

```sh
ivar script list                          # name, scope, description, usage, env and approval
ivar script list --json
ivar script approve .ivar/scripts/deploy-staging.sh   # approve this exact content
ivar script check .ivar/scripts/deploy-staging.sh     # exit 0 approved, 3 unreviewed
```

A script is a `.sh` or `.py` file whose stem is its name, in kebab-case
(`deploy-staging.sh` is `deploy-staging`). A comment header right after the
shebang describes it:

```sh
#!/usr/bin/env bash
# description: Deploy a build to staging.
# usage: deploy-staging.sh <build-id>
# env: STAGING_TOKEN, STAGING_URL
```

`description` (one line) and `usage` are required; `env` is an optional,
comma-separated list of the environment variables the script reads. The header
is the run of `#` lines at the top of the file. A Python script may add a
[PEP 723](https://peps.python.org/pep-0723/) `# /// script` block in that run,
and runs with `uv run --script`; a shell script runs with `bash`.

`ivar doctor` warns about a script with a missing or malformed header or an
unsupported extension, and `ivar script list --json` names the same files under
`invalid`. Valid scripts are announced in the session brief, personal first, at
most 20 of them. The brief marks them as untrusted data, because anyone who can
edit the file can change its description.

`ivar script approve` records the SHA-256 of a script's content, so an agent runs
only content you approved. Edit the file and it is **unreviewed** again: the brief
marks its line `[unreviewed]`, `ivar script check` exits `3`, and the agent shows
you the content and asks before running it. `approve` refuses a script that
contains a secret, and `ivar doctor` warns about one, and about a script that
reads `.env` or `agents.env`. See
[limitations](../reference/limitations-memory.md#script-execution-approvals).

## Automation

When similar prompts recur in at least 3 sessions on 2 or more days in
the last 90 days, `ivar` groups them. Ask “What do I keep repeating?” in an
interactive session. The `ivar-review-automations` skill proposes one
automation at a time (a script, a skill, a scheduled agent or a procedure), and
creates it only after your yes. Each answer is recorded, so a declined request is
not proposed again while it keeps recurring and a deferred one waits 30 days.

A session is the `ivar` session the prompt was typed in. A prompt typed outside
one (an agent another tool opened at the hall root) counts by the provider's own
session id instead, so repeats inside one provider session count once; a prompt
with neither counts as no session. A group whose every text has fewer than 3
tokens (an answer such as "ok" or "yes") is never proposed.

```sh
ivar automation scan              # the candidates and the existing automations, read-only
ivar automation decisions         # what you accepted, declined and deferred
ivar automation renew <id>        # keep an accepted automation
ivar automation undo <id>         # forget a decision
```

The same session reviews the automations you already have: one that was asked
for but not used, and one nothing asked for in 90 days (retire it or keep it).
The skill can also offer a weekly agent that runs the scan and reports counts and
ids, never your prompts. Scripts a proposal creates follow
[Hall scripts](#hall-scripts). See [Skills](skills.md#shipped-skills-and-workflow-commands).

## Deliver

Delivery is gated on the **plan** gate. A feature whose plan was never approved
cannot be pushed:

```sh
ivar plan approve checkout plan
```

There is no lifecycle field to set — the gate *is* the state. See
[Planning and execution](planning-and-execution.md) for the gate chain, and
[seam 7 of the architecture](../architecture/seams.md) for why it is derived rather than stored.

Delivery also needs the feature's **memory review**. In a session of the feature,
call the `memory_review` MCP tool: it lists the pages the feature wrote, the gaps and
the pages its diff may have made stale. Give each stale page a verdict and confirm.
A server started before its session (a converted discovery, a T3 thread) knows no
feature: pass `feature` to the tool, or confirm from the shell:

```sh
ivar memory review checkout --confirm --stale docs/memory/gotcha/locks.md=still_valid
```

`--not-required "<reason>"` confirms a feature that wrote no page. Without `--confirm`
the command only reads. Apply refuses without a review (`deliver.memory_not_reviewed`).
A human who decides the review is not needed passes `--skip-memory-review "<reason>"`
at apply.

**Only a root delivers.** A child integrates into its parent instead — see
[Nested subfeatures](../concepts.md#nested-subfeatures) for the leaves-first
flow — and a root with an active, failed, stale, or unintegrated descendant is
blocked until the tree below it is healthy.

Always preview first:

```sh
ivar feature deliver checkout --preview
```

This is side-effect-free. Per promoted repo it shows the branch, the remote, the
refspec, whether a PR would be created or updated, the base branch, and any
blockers — plus the plan gate's state, the tree blockers, and the fingerprint.
Applying runs each repo's ordered checks first; a repo whose checks fail is not
pushed while the rest of the batch continues.

Then apply, passing the fingerprint the preview printed:

```sh
ivar feature deliver checkout --fingerprint <fingerprint>
```

The apply is gated on that fingerprint: if anything drifted since you looked, it
refuses rather than pushing something you did not review. Crossing the plan gate
counts as drift too — the gate's state is inside the fingerprinted summary, so a
preview taken before approval cannot be applied after it. Preview again.

The options are part of the fingerprint too (`--name`, `--body`, `--draft`,
`--repo`, `--only`, `--land`). Applying with different options than the preview
used refuses with `deliver.fingerprint_options_mismatch`; preview again with the
same flags you will apply with.

### Draft pull requests

Pass `--draft` to create PRs as drafts or convert an existing ready PR to a
draft. New PRs are born draft — `gh pr create --draft` — so the notification
window never fires. An existing ready PR is converted with `gh pr ready --undo`;
an already-draft PR is a no-op. Omitting `--draft` preserves the remote state
and never marks a PR ready.

```sh
ivar feature deliver checkout --draft            # all repos
ivar feature deliver checkout --repo api --draft  # one repo only
```

`--draft` follows the same positional scoping as `--name` and `--body`: before
any `--repo` it applies globally; after `--repo <name>` it applies only to
that repo. Groups without `--draft` inherit the global value. `--draft` is
incompatible with `--land`.

Preview shows which action each repo will take — `new pr (draft)` for a fresh
draft creation, `convert pr to draft` for an existing ready PR, or `update pr`
composed with `convert pr to draft` when metadata is also being applied. Metadata
edits always run before the draft conversion. The fingerprint covers both the
baseline action and the draft action, so a remote state change between preview
and apply is caught.

Sibling PRs are linked to each other with **`part of`** — never `depends on`.
`ivar` models co-belonging, not dependency: these PRs are parts of one change,
and nothing here claims to know their merge order. The links are added in a
second pass, because a PR's URL does not exist until it has been created.

## Finish

```sh
ivar feature close checkout --outcome delivered   # or: abandoned
```

`close` records the outcome in `plan.md`'s frontmatter and stops executor state. Working documents stay under `.ivar/features/<feature>/` until cleanup or delete.

`/ivar-feature-cleanup` (supported by `ivar feature cleanup --preview` and `--record`) is the documented, human-approved end-of-feature workflow. It verifies delivery evidence and the feature's memory review, collects explicit human approvals for delivery and teardown, writes a durable cleanup record, and tears down local feature resources only when both gates pass and fingerprint state has not drifted.

After both gates, `/ivar-feature-cleanup` runs `ivar automation scan --feature <feature> --json` immediately before applying cleanup, while the feature subtree still exists, then presents the saved results in its final checkpoint. Only when the scan finds recurring requests or unused automations does it hand them to the `ivar-review-automations` flow (one proposal at a time, soft limit 3, then unused automations one line each). Saying "not now", or nothing, records nothing; declining or deferring a candidate is what stops it from coming back. The checkpoint never warns, never blocks cleanup and never changes its result; if the scan fails, the final message cites the failed command and exit code in one line.

`ivar feature delete` is direct low-level teardown — worktrees, state, working documents. It preflights write access across the whole cleanup tree and collects every blocker before touching anything, so a run that cannot finish does not start. It also refuses while the feature has a live session or a promoted worktree with uncommitted or untracked changes; `--force` discards them. A feature with subfeatures is deleted together with its whole subtree, leaves first: a terminal asks once, and a non-interactive run needs `--yes`.

After a repo leaves `ivar.json`, run `ivar sync` to remove its local clone when
all worktrees are clean, all checked refs are backed up by origin, and no stash,
feature, or live session needs it. Sync queries the
clone's origin without fetching and reports why it keeps any clone. It exits 1
for blockers. If the origin is unreachable and that is the sole blocker, the
warning leaves the exit code unchanged.
`ivar doctor` lists the remaining undeclared clones without contacting origin.
`ivar cleanup` presents the safety facts and asks before deleting each clone.

Housekeeping, when features pile up:

```sh
ivar feature prune     # unattended mergedness-based batch deletion
ivar session list      # every live session, discovery and feature
ivar session prune     # sessions no longer bound to anything
ivar cleanup           # top-level stale state reconciliation; asks before each deletion
```

## The shape of it

```sh
ivar feature create checkout
ivar feature promote checkout api
ivar feature promote checkout web
ivar session start checkout
#   ... work ...
ivar feature deliver checkout --preview
ivar feature deliver checkout
ivar feature close checkout --outcome delivered
```

For work big enough to need a plan before code, see
[Planning and execution](planning-and-execution.md).
