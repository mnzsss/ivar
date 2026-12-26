# Evaluating context quality

Use this procedure locally to establish the M1 baseline and compare a later
change in what a session receives. Keep hall content, query labels, prompts,
session logs and per-task results local. M1 collects evidence. The quality
gate starts in M2.

## Prepare the task set

Use the labelled JSONL workflow from [`ivar memory eval`](../reference/commands/memory.md#ivar-memory-eval).
Export representative queries from local usage, label the relevant memory
pages and freeze the labels before running either variant.

```sh
labels_dir=$(mktemp -d)
ivar memory eval sample --out "$labels_dir/context-labels.jsonl"
# Fill in each expected list in the local label file before evaluating it.
ivar memory eval run "$labels_dir/context-labels.jsonl" --k 3
```

Record hit@k, recall@k, MRR and the number of skipped labels as retrieval
diagnostics. The harness evaluates retrieval ranking. For session quality,
use those same queries as the retrieval cases in a fixed task set. Add
representative tasks requiring hall policy, instructions, skills or tools,
and define expected outcomes, policy checks and what counts as rework before
scoring. Choose the cost metric used to decide a gain before comparing results.
Run and score those sessions manually.

## Run and score

1. Pair the baseline and intervention on the same hall revision, task, provider,
   model and harness version. Record the configuration and vary only the
   intervention. Alternate which variant runs first across pairs.
2. Run at least five serial repetitions per task and variant with cold caches.
   Start fresh sessions, reset task state between runs and clear or disable
   prompt caching where the provider permits it. Verify cache reads from the
   harness usage and record any cache state you cannot control.
3. Record task success and policy compliance as pass or fail and count rework
   as corrective attempts required to reach the expected outcome. These are the
   quality metrics that must not regress.
4. Record initial input tokens, total input and output tokens summed across
   requests, cost and tool calls. Use the same counting rules for both variants.
   Use [`ivar context report`](context-report.md) and the local harness logs
   for observed usage. Count tool calls from the local trace. Record unknown
   values as unknown.
5. For source diagnostics, trace `configured ⊇ available ⊇ loaded ⊇ used`.
   Start with [`ivar context inspect`](context-inspect.md) for declared or
   discovered sources. Verify which the harness made available, which it loaded
   and which the trace shows the session used. Record the evidence and the
   unknowns at each step. Record `unattributed` from the usage report as the
   observed input the inventory could not explain.
6. Report the median and range for each metric across serial repetitions. Keep
   per-task outcomes available locally so aggregate medians cannot hide a
   policy failure. An intervention wins only when the evidence shows
   non-inferior quality on all three quality metrics and a cost gain.
   Record **inconclusive** when the sample cannot decide either condition.

## Scenario: `ivar context optimize`

Evaluate a reorganisation as the intervention. Both variants use the same hall
revision; the intervention is the hall after you applied the proposals you
approved from `ivar context optimize`, and the baseline is the hall before.

1. Freeze the task set and labels first. Commit the baseline hall revision.
2. Run `ivar context optimize`, review each diff, and apply only the proposals
   you would accept in real use with `ivar context optimize --apply <id>`.
   Record which ids were applied, refused and recommended, and the validation
   result the report printed.
3. Check that no `ivar:policy` block changed (`git diff` on `HALL.md` shows
   nothing inside the markers) and that policy compliance is scored on the
   intervention as on the baseline.
4. Run both variants as described above. The cost gain to look for is the
   initial input tokens and total tokens that the moved or removed context
   saved; the quality metrics must not regress.
5. Report the result in the template below. Until you have run it, the result
   for this scenario is **inconclusive**: the agent that wrote the command did
   not run it.

To return to the baseline, restore each file from
`.ivar/context/proposals/backup/<id>/` as the apply report describes, or check
out the baseline revision.

## Scenario: deferred Hall handoff summaries

Run the paired procedure above in an authorized Hall for both Claude Code and Codex.
For each harness, freeze the same prompts, task state, configuration, model and skill
inventory for baseline and intervention; record harness versions and the inventory by
scope, name and description. Include open unaddressed Hall handoffs, addressed Hall
handoffs, feature handoffs and expired records. Include prompts that do not name a skill,
tasks requiring no skill, a change of objective and a forced return to an earlier task.
Freeze the expected first skill opened, evidence of actual application, and scoring for
each control before running. Verify native availability and indexing as well as automatic
opening and application; score the no-skill, objective-change and resumption controls.

For a deferred summary, call `memory_handoff_list` with `hall: true, limit: 5` and
identify the same ID shown in the brief. Compare initial input and peak input across the
session, including cache in both, using the same accounting for each variant. Record new
input, cache and output tokens separately. Acceptance requires a reduction in initial
input or peak input without increasing the other, and no regression in skill indexing or
automatic opening and application for prompts that do not name the skill. Record missing
evidence as unknown with its reason; do not treat unknown as a pass. Repeat only failed
criteria and stop after acceptance. Keep private history and credentials in the Hall.

The offline implementation and tests do not establish product acceptance: the paired
session evidence is unknown until this scenario is run in an authorized Hall.

## Scenario: local skill ranking

Reserve real requests in an authorized Hall for Claude Code and Codex. Freeze the
requests, expected canonical skill IDs, expected first opening and evidence of
application before replay. Include requests without an explicit skill name, a
request that needs no skill, a repo change, and requests with no history or
ambiguous history. Freeze the Hall and worktree revisions, catalog, history
cutoff, provider settings, profiles, phase inputs, harness versions and models
for both variants. Keep requests, labels and traces inside the Hall.

1. From the Hall or session view being evaluated, run the paired evaluator once
   per frozen request. Supply the frozen `--repo` and `--phase` when the task
   specifies them.

   ```sh
   ivar --json context skills --query "$request" --compare-flat > "$local_report"
   jq '{ranked: [.candidates[].id], flat: [.flat_candidates[].id]}' "$local_report"
   ```

   Both lists come from one inventory and eligibility pass. The metadata-only
   control uses name and description matches. Both variants use the same
   tokenization, top-eight limit and canonical ID tie-break. Score each ordered
   list against the frozen labels and record hit@8 and recall@8 in a local
   evaluation report.
2. For each harness, pair fresh sessions as described above. Use the flat control
   and ranked suggestions under the same on-demand conditions. Give the harness
   neither an explicit skill name in the request nor any added initial context.
   Verify the eligible native catalog and configured policy in both variants.
   Record whether the harness opened the expected skill automatically and whether
   the resulting work applied it, using local traces and the frozen rubric.
3. Track retrieval, opening and application separately. Record observed initial,
   total input, cache and output tokens from local harness telemetry with the same
   accounting in both variants. Record unknown measurements and their causes.
   Share only aggregates. The offline gate establishes implementation behavior.
   Product acceptance stays pending while either harness lacks the paired
   retrieval, use or token evidence.

## Baseline report template

Copy this template into a local report for your hall.

| Field | Entry |
| --- | --- |
| Method (hall revision, variants, provider/model/harness, cache controls, repetitions and scoring rules) | |
| Coverage (task mix, source classes, labelled queries, skipped labels) | |
| Limits (unknown metrics, missing evidence, cache constraints) | |
| Result and rationale | |

| Numbers | Baseline median (range) | Intervention median (range) |
| --- | --- | --- |
| Success rate | | |
| Policy compliance rate | | |
| Corrective attempts | | |
| Initial input tokens | | |
| Total tokens | | |
| Cost | | |
| Tool calls | | |
| Configured / available / loaded / used | | |
| Unattributed input tokens | | |
| Hit@k / recall@k / MRR | | |
