# Cross-repo contracts

A contract says that two repos in the hall must keep agreeing: a producer
(an API, a binary) and a consumer (a client, its documentation). Delivery runs
the contract's script before the first write, and refuses when the pair no
longer agrees.

Assumes a feature with both repos promoted — see [Day to day](day-to-day.md).

## Declare it in `ivar.contracts.json`

The file sits at the hall root:

```json
{
  "version": 1,
  "contracts": [
    {
      "id": "checkout-api",
      "decision": "checkout-api-shape",
      "producer": { "repo": "api", "paths": ["schema"] },
      "consumer": { "repo": "web", "paths": ["client"] },
      "script": "checkout-api.sh"
    }
  ]
}
```

- `id` and `decision` are kebab-case. `decision` is the slug of the page
  `docs/memory/decision/<slug>.md` that records why the pair must agree.
- `paths` are exact paths or directory prefixes in that repo. There are no globs.
- `script` is a plain file name in `.ivar/scripts/`, with the usual header.
- A contract is *triggered* when the feature changes a path of either side.
  A change elsewhere triggers nothing, and delivery behaves as without the file.

## Approve the file and the script

Nothing runs until a person has read it:

```sh
ivar script approve ivar.contracts.json
ivar script approve .ivar/scripts/checkout-api.sh
```

An approval is bound to the exact content. Editing either file makes the next
preview list the contract as blocked until it is approved again.
`ivar feature deliver <feature> --preview` lists the triggered contracts and
never runs a script.

## What the script receives and prints

Applying runs each triggered script with `bash`, from the consumer's checkout,
with four arguments: the producer's checkout, the consumer's checkout, the
producer's revision and the consumer's revision. Exit `0` means the pair agrees.

A script may also print one JSON document on stdout. The evidence has exactly
two artifacts, one per role, each with the SHA-256 of what was checked and
whether it passed:

```json
{
  "version": 1,
  "artifacts": [
    { "role": "released", "sha256": "<64 hex>", "passed": true },
    { "role": "candidate", "sha256": "<64 hex>", "passed": false }
  ]
}
```

`released` is what consumers run today; `candidate` is what this delivery would
release. Printing nothing means the exit code alone decides. Malformed
evidence, a non-zero exit or any artifact with `passed: false` refuses the
delivery with `deliver.contract_failed`, and `details.failed_roles` names the
roles that failed. Nothing is pushed. A passing run is recorded in
`contract_results` of the delivery output.

Which role failed tells the cases apart:

| `failed_roles` | Meaning |
| -- | -- |
| `candidate` | The new artifact breaks what the documentation promises: fix it. |
| `released` | The documentation is ahead of what is published: wait for the release. |
| none, and exit `0` | Both agree: delivery proceeds. |

Where the artifacts come from, and what the reported hash covers, is the
approved script's responsibility. `ivar` does not download or build anything.

## Valid syntax is not real behavior

A contract proves only what its script exercises. A schema that parses, a
document that is well formed or a binary that starts are checks of syntax, not
of behavior. Write the script so it runs the consumer's real use against the
producer, as the two pilots in `tests/personas/contract_pilots.rs` do with
local stand-ins: one compares the same documentation against a `released` and a
`candidate` binary, the other breaks a client by changing an API and is refused.
