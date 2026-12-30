# Planning in Linear

A feature is planned in one of two places. Both have the same three gates, the
same run and the same delivery.

| | On disk | In Linear |
| --- | --- | --- |
| How it starts | `ivar feature create checkout` | `ivar feature create checkout --issue ABC-123` |
| Requirements | written in `requirements.md` | the issue's description |
| Analysis | written in `analysis.md` | a document attached to the issue |
| Contract of each task | written in `tasks/NN-*.md` | a sub-issue |
| `plan.md`, and the rest of each packet | written on disk | written on disk |

Each feature keeps its own mode, so both live in one hall and on one repo. There
is no setting in `ivar.json`: the issue decides.

You read and edit the text in Linear. `ivar` copies it to the feature's planning
files, because [an approval holds for a file](planning-and-execution.md). It only
reads Linear. Your agent writes there, with the Linear tools it already has: say
"do ABC-123" and the shipped `ivar-plan-linear-issue` skill takes it from there.

## Before the first issue

The hall declares Linear's MCP server and you sign in once per machine:

```sh
ivar mcp add linear
ivar mcp auth linear
```

`ivar` uses the server named `linear`. With no server of that name, it uses the
only one that points at `mcp.linear.app`. There is no other key to create.

## From the issue to the plan

```sh
ivar feature create checkout --issue ABC-123     # requirements.md
ivar plan refresh checkout --analysis <link>     # analysis.md, the link is needed once
ivar plan create checkout plan                   # plan.md, which stays on disk
ivar plan refresh checkout                       # the contract of each task
ivar plan refresh checkout --check               # only show what differs
```

`--short` with `--issue` takes the short path: `plan.md` alone, one gate.

A packet names its sub-issue with a marker, and the refresh fills it with the
title, the link, the blockers and the description:

```markdown
<!-- linear:ABC-124 -->
<!-- /linear -->
```

A feature with a single task needs no sub-issue: its marker names the issue.

`ivar feature create <name> --issue <issue>` refuses an issue that another open feature of the
hall has, and one that is in progress in Linear, because someone else may be on
it. It creates nothing when Linear does not answer.

When a creation stops halfway, for example on a full disk, its link to the issue
can stay. `ivar feature create <name>` with no `--issue` is then refused with
`linear.unfinished_create`: run it again with `--issue`.

## When the text changes

`ivar` compares the copy with Linear on `ivar plan approve`, on
`ivar feature execute start` and `checkpoint`, on `ivar feature deliver` and on
`ivar feature integrate`. A different text is refused with `linear.changed` and
the difference. To go on, run `ivar plan refresh <feature>` and approve again,
in order, every gate that `ivar plan status <feature>` shows as
`needs-revision`. With a run open, continue it after that with
`ivar feature execute start <feature> --resume`. When the plan changed, the
refusal says how to accept the new one.

A refresh only copies text. Three things are yours to do, and it exits `1` until
they are done:

- write the packet of a new sub-issue;
- remove the packet of a canceled one;
- name the analysis document with `--analysis <link>`, when `analysis.md` has
  none in Linear.

| Counts as a change | Does not count |
| --- | --- |
| title, description, the analysis document | status, assignee, labels, estimate |
| a task added, removed or canceled | comments |
| the blocking between tasks | a ticked or unticked criterion |

An edit made to the copy on disk counts too: Linear is the source of the text.

`ivar plan status`, `ivar feature status` and `ivar session connect` show the
issue without reading Linear.

## When Linear does not answer

The refusal has a code of its own, so it never reads as a change:

| code | what happened |
| --- | --- |
| `linear.no_server` | the hall declares no Linear server |
| `linear.not_signed_in` | there is no login on this machine, or Linear refused it |
| `linear.unreachable` | no answer in time, or a failed request |
| `linear.unreadable` | Linear answered something this version does not understand |
| `linear.issue_not_found` | the issue is gone, or your login cannot see it |

You can decide to go on without comparing, with
`--skip-linear-check "<reason>"`. The reason stays in the feature. The flag only
works when nothing could be compared: it never lifts `linear.changed`.

## The link on disk

`.ivar/features/<feature>/planning/linear.json` (version 1) is what makes a
feature planned in Linear. It holds `issue`, `url`, `short`, `analysis` (the
document's id) and `skipped`, one entry with `at`, `command`, `reason` and
`cause` for each comparison someone skipped. It travels in the
[feature snapshot](../reference/on-disk-format.md#feature-snapshots).

When the file is missing and the copy still says it came from Linear, the
commands refuse with `linear.link_missing`, and `ivar plan refresh <feature>`
writes it again. The new file has neither the analysis document nor the skipped
checks, so name the document again with `--analysis <link>`.

When `issue` or `url` holds something that cannot be an identifier or an
address, the commands refuse with `linear.link_invalid`. Delete the file and run
the same refresh. A feature on the short path has no copy to write it from:
correct the field in the file by hand.

The limits of this mode are in
[Limitations](../reference/limitations.md#planning-in-linear).
