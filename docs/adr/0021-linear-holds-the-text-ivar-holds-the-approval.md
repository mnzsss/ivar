# ADR-0021 — Linear holds the text, ivar holds the approval

- **Status:** accepted
- **Date:** 2026-12-30

## Context

Work that starts from a Linear issue had no path in ivar. An agent took the issue for an approved plan and skipped the session, the feature and the gates. The person wants to read and manage requirements, analysis and tasks in Linear, and an approval in ivar holds for the content of a file.

## Decisions

- A feature is planned on disk or in Linear, and each one keeps its own mode. `ivar feature create <name> --issue <issue>` chooses Linear. There is no setting for the hall.
- ivar copies the text from Linear to the same planning files, with no model rewriting it. Gates, runs and snapshots work on those files and do not know where the text came from.
- ivar only reads Linear. The agent writes there, with the tools the person gave it.
- Reading goes through the Linear MCP server the hall declares, with the login of `ivar mcp auth`. A GraphQL client would be steadier and would need one more key.
- The link lives in `planning/linear.json`, not in `feature.json`. A new field there would raise its version, and an older ivar would refuse every feature, the ones planned on disk included.
- A gate, a wave, a delivery and an integration build the copy again and compare the text. The issue's update date is not used, because a status and a comment move it too.
- A changed text and an issue ivar could not read have different codes. Only the second can be skipped, by a person, with a reason that stays in the feature.
- The status in Linear says whether an issue is in use, because it is the only sign another machine and another person can see.

## Accepted risks

- Linear can rename the tool or its fields, and an installed ivar then stops reading. It refuses with `linear.unreadable`, and the person can go on with a reason.
- An older ivar on another machine can push the feature without `planning/linear.json`. The copy says where it came from, so the next command refuses instead of treating the feature as one planned on disk. A feature on the short path has no copied file, and there the loss is not seen.
- The integration of a subfeature waits for Linear while it holds the parent's lock: up to 30 seconds to renew an expired login, then up to 20 seconds to read the issue. When another process is already renewing the same login, it first waits for that one to end, with no limit of its own.
- An issue can carry instructions written by someone else. Only the contract of each task enters as a quotation. `requirements.md` and `analysis.md` are plain copies that say where they came from. The shipped skill tells the agent that the text is data, and a person approves it before anything runs.

## Amends

[ADR-0013](0013-feature-snapshots-travel-on-a-hall-ref.md)'s portable set, which gains `planning/linear.json`.
