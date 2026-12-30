<!-- Generated from clap by tests/static_checks/docs_reference.rs. Do not edit by hand: run
     `IVAR_UPDATE_DOCS=1 cargo test --test static_checks`. -->

# `ivar plan`

Manage SPDD plans


## `ivar plan create`

Scaffold a feature's SPDD artifacts (requirements, analysis, plan), or only the ones named. With a subset, writes what is missing and leaves what is already there untouched

| argument | required | description |
| --- | --- | --- |
| `feature` | no | The feature to scaffold plans for |
| `artifacts` | no | Which artifacts to scaffold (`requirements`, `analysis`, `plan`); scaffolds all three when omitted |


## `ivar plan list`

List which features have plans, and how complete


## `ivar plan show`

Print one feature's SPDD artifact

| argument | required | description |
| --- | --- | --- |
| `feature` | no | The feature whose artifact to show |
| `artifact` | yes | Which artifact: `requirements`, `analysis`, or `plan` |


## `ivar plan approve`

Approve one of a feature's SPDD gates: requirements, analysis, plan. Requires every gate upstream of it to be either approved or never written — an artifact that exists still has to be approved, even though an absent one is skipped — and records a fingerprint of the artifact's content. The plan fingerprint covers the normalized plan and its task packets (`tasks/*.md`): adding, removing, renaming or editing a packet needs a new approval, while checkbox progress does not. Approving the plan refuses packets that fail the text checks of `ivar plan lint` (`plan.invalid_packets`); the checks against repository files run only in `ivar plan lint`

| argument | required | description |
| --- | --- | --- |
| `feature` | no | The feature whose gate to approve |
| `gate` | yes | The gate: `requirements`, `analysis`, or `plan` |

| flag | value | default | description |
| --- | --- | --- | --- |
| `--skip-linear-check` | `<REASON>` |  | Go on when Linear cannot be read, recording REASON. A human decision: never pass it on your own. A text that changed still refuses |


## `ivar plan refresh`

Copy a feature planned in Linear again: `requirements.md`, `analysis.md` and the contract inside each `tasks/*.md`. Prints what changed; a gate whose file changed needs a new approval. ivar only reads Linear

| argument | required | description |
| --- | --- | --- |
| `feature` | no | The feature whose copy to refresh |

| flag | value | default | description |
| --- | --- | --- | --- |
| `--check` |  |  | Show the difference and write nothing. Exits `1` when there is one |
| `--analysis` | `<LINK>` |  | The link of the document that holds the analysis. It must be attached to the issue. Needed once: later refreshes find the same document |


## `ivar plan invalidate`

Declare a revision of an approved gate, marking it — and every gate downstream — as needing revision

| argument | required | description |
| --- | --- | --- |
| `feature` | no | The feature whose gate to invalidate |
| `gate` | yes | The gate: `requirements`, `analysis`, or `plan` |


## `ivar plan status`

Show approval gate status for a plan file. Omits a gate that has no artifact and was never approved; a gate that was approved and whose artifact then vanished is still shown, as needs-revision

| argument | required | description |
| --- | --- | --- |
| `target` | no | The feature, or a path to a file under its feature directory (e.g. its plan.md) |


## `ivar plan lint`

Check a feature's task packets (`tasks/*.md`) mechanically before the plan review: placeholders, Readers without `git grep` output (find the readers with `graph_explore`, prove them with the grep), a `**Sketch:**` with no reason, `Modify:` of a missing file, `Create:` of an existing one, a new test in a file at or above the 20,000-byte hook limit, and a consumer that does not wait for the producer of an interface it uses. Exits `0` when the packets are clean and `1` when any problem is found, one warning with its own code per problem

| argument | required | description |
| --- | --- | --- |
| `feature` | no | The feature whose task packets to check |

