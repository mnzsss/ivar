# ADR-0016 — Context selection through native harness mechanisms

- **Status:** Accepted
- **Date:** 2026-12-09
- **Accepted:** 2026-12-11

## Context

Profiles need to reduce initial model context while keeping infrequently used tools discoverable. MCP catalog size, bytes sent in a model request, and tokens visible to the model can differ. CTX-R064 asks how native tool search changes filtering and measurement.

## Decisions

### D1 — Emit filters and agents through the harness

Materialise a selected profile through the harness's native configuration. Codex maps per-server `tools.allow` and `tools.deny` to `enabled_tools` and `disabled_tools`, respectively. Codex project settings require a trusted project. Claude Code maps `tools.deny` to `permissions.deny` rules. For Claude Code, reject any resolved profile with a per-server `tools.allow` before starting or reconnecting the session, and name the affected server in the error. Support requires a native allow-only mechanism that excludes newly added tools by default. Profile resolution does not enumerate third-party tools ([ADR 0017, D7](0017-profile-precedence-and-the-local-overlay.md#d7--names-are-checked-before-the-session-exists)), and a deny list derived from a catalog snapshot would leave later additions available.

Claude Code's `alwaysLoad` controls schema loading. Emit agents in each provider's native format and connect directly to the configured MCP servers. The guard remains the enforcement point. Schema visibility grants no permission.

### D2 — Prefer native deferral when the goal is lower initial context

Where the exact harness, model and route support search, prefer native deferral for tools the user wants to keep available. Preserve explicit allow and deny selections. If deferral support is unknown or unavailable, keep the harness's ordinary loading behavior. By default, ivar hides nothing. The doctor presents measurements and suggestions for the user to accept. Catalog size alone supports no claim of token savings.

### D3 — Account for catalog size and observed use independently

- **Static** inventory records the configured server. Its tool count and schema cost are unknown without catalog evidence.
- **Active** measurement with `ivar context inspect --live-mcp --class tool_schema --json` calls MCP `tools/list` directly. Count a deferred tool once per catalog entry, with the byte length of its compact JSON definition, including the input schema and excluding the protocol envelope. The harness's deferral setting has no effect on this catalog measurement. An unavailable catalog stays unknown. See [MCP catalog cost](../guides/context-inspect.md#mcp-catalog-cost).
- **Observed** request totals include whatever the provider charges as input, including cached input. For per-tool attribution, record the tool name and bytes of the representation exposed on that request when the harness reports them. A name or namespace hint contributes its observed bytes, and a subsequently loaded definition contributes its observed schema bytes on the request that carries it. If telemetry gives no per-tool evidence, leave the schema bytes unknown. Store no schema, description, arguments or result text. Count discovery separately from execution. A search hit is zero executions of that MCP tool, and an actual invocation contributes one call.

The current importers store usage and aggregate call counts. Claude Code counts logged assistant `tool_use` blocks, and Codex counts logged response items whose type ends in `_call`. Those totals can include search calls. The importers leave per-tool request schema bytes and the first request that exposes a schema unknown.

The existing fake-catalog test verifies opt-in schema byte counts. CTX-R064 records the remaining limitation here. A fake harness would have to supply the schema observation that ivar currently lacks. Verifying deferral, discovery and invocation requires a runtime trace from the harness, alongside the catalog measurement. [Catalog measurement test](../../tests/unit/action/context/mod.rs#L841)

### D4 — Instruction delivery

A session runs in its view dir under the hall root. Codex loads instruction files from the trusted project root down to the working directory, and Claude Code loads `CLAUDE.md` from every parent directory, so both load whatever the root files hold, whatever profile the session has. Filtering the view dir alone filters nothing while the root files carry all of `HALL.md`.

- **The root carries policy only.** When `HALL.md` has an `ivar:policy` block, `ivar sync` writes the root `CLAUDE.md` and `AGENTS.md` as generated files, not symlinks. Each starts with `<!-- ivar:generated derived_from="HALL.md" -->` and holds the `policy` regions of `HALL.md`, then one line saying the rest of the hall instructions is delivered inside an ivar session and lives in `HALL.md`. A root file without the marker is the user's and is preserved as a conflict, as before.
- **The view dir carries the rest.** The session's generated `CLAUDE.md` / `AGENTS.md` is derived from `HALL.md` without its policy regions, filtered by the resolved profile (`sources`) and with the `on_demand` stubs. Policy is therefore delivered exactly once, from the root.
- **No policy block, no filtering.** All of `HALL.md` is `policy` until it has a marked block, so the root alias stays the symlink to `HALL.md` and the view dir adds nothing. Instruction filtering is reported as unavailable for that hall (`ivar doctor` hint `instructions.filtering_unavailable`: add an `ivar:policy` block), never as zero.
- **Reversible and idempotent.** Re-running `ivar sync` rewrites nothing that is current. Removing the policy block restores the symlink, and with it the full content at the root. Invalid policy markers leave the root files alone.
- **Outside a session** an agent opened at the hall root gets the policy and the pointer line, not the rest of the hall instructions.
- The hall's guard wiring (`.claude/settings*.json`, `.codex/config.toml`, the Codex trust entry, hooks and MCP config) is not touched. Not loading an instruction is visibility, not permission: the guard stays the enforcement point.

### D5 — Skill delivery

A harness reads project skills from the hall root's skill dirs (Codex: `.agents/skills` from the trusted project root down to the working directory; Claude Code: `.claude/skills`, and possibly a parent's), and a session runs below the root. A root link therefore exposes a hall skill to every session whatever its profile, and filtering only the view dir filters nothing.

- **The root exposes no hall skill by default.** ivar links hall skills (both roots, `.ivar/skills/` and `.ivar/skills-local/`) into the session's view dir (`.claude/skills` for Claude Code and T3, `.agents/skills` for Codex), filtered by the resolved profile's `skills` selection. A disabled skill is not linked. Repo skills keep their per-feature scoping and are not filtered. The shipped `ivar-*` skills are ivar's workflow, not hall skills, and stay where they are.
- **Written before the harness launches.** The links are made when the view dir is materialised, from the committed sources, so the first session after a clone has its skills without `ivar sync` ([MNZS-650](https://linear.app/mnzs/issue/MNZS-650/make-hall-skills-available-to-the-first-codex-session-after-a-clone)). An unresolvable profile fails open and warns (`context.skill_filter_unavailable`): hiding on a guess is worse than loading.
- **Outside a session** an agent opened at the hall root gets no hall skills.
- **Exception, opt-in (`skills.expose_at_root`, `ivar.json` v7).** A hall that wants a thread opened at the root without a session to see its skills can set it. ivar then links every enabled hall-wide skill into the root skill dir of each configured provider that has one (Claude Code and T3, Codex), accepting that a profile's `skills` filter no longer hides them (`context.skill_filter_bypassed_at_root` warns). A path ivar did not create is never overwritten (`skill.sync.root_conflict`), a link that already reaches the skill is adopted, skills scoped with `repos:` are not linked, and the links are excluded in `.git/info/exclude` because they are absolute and personal to a clone. The default is unchanged.
- **Migration.** `ivar skill sync` and `ivar sync` remove the root links ivar recorded in `.ivar/skills*/state.json`, for every provider, and drop their records. A path that is no longer the link ivar made, and anything ivar never recorded, stays. A second run changes nothing. `ivar skill doctor` reports a leftover link as `skill.root_link_stale`.
- **Fallback.** Where a harness reads skills only from a place ivar does not own, its skill filtering is `partial` with the reason. User-level (`~/.claude/skills`, `~/.agents/skills`) and plugin skills are `external` and never filtered.
- The hall's guard wiring (`.claude/settings*.json`, `.codex/config.toml`, the Codex trust entry, hooks and MCP config) is not touched. Not loading a skill is visibility, not permission: the guard stays the enforcement point.

### D6 — MCP tool filter delivery

The effective filter of a hall server is its `tools` in `ivar.json`, narrowed by the resolved profile's selection for it. A layer never widens: a tool the server's own list excludes stays excluded.

- **Written before the harness launches,** into the session's view dir when it is materialised, never the hall root: Claude Code gets `permissions.deny` rules in `.claude/settings.local.json` (it neither shows nor runs a denied tool), Codex `enabled_tools` / `disabled_tools` on the server's table in `.codex/config.toml`. Ivar owns only those entries (Claude Code: the rules it lists in `.claude/ivar/tool-filters.json`; Codex: the two keys on this hall's tables). The user's other entries, keys and comments survive, and an empty filter removes what ivar wrote.
- **No allow list for Claude Code.** A profile `allow` for a server stops `session start` and `session reconnect` (`profile.mcp_allow_unsupported`) naming the server. A server's own `allow` is reported `context.tool_filter_unsupported` and not applied.
- **Untrusted Codex hall.** Codex loads project config only from a trusted project. The doctor error `codex.hall_untrusted` stands and the filter is reported `context.tool_filter_not_applied`; ivar writes nothing.
- **Deferral is unknown, so no `alwaysLoad`.** The compatibility table records tool search as `unknown`, so ivar emits the deny and allow lists and no `alwaysLoad`.
- **Suggestions, not defaults.** `ivar context inspect --live-mcp` names the heaviest tools per server with their schema bytes. The user accepts one by editing `ivar.json`.
- T3, OpenCode and OMP are reported `context.tool_filter_unsupported`.
- A filter grants no permission: the guard decides the same requests the same way under every profile, and the agent cannot lift a filter, because the guard denies writes to the view's provider config layers and to ivar's rule list.

### D7 — Native agents

A subagent can run with a narrower context than its session through each harness's own agent definitions.

- **Which profiles.** Every profile of the resolved `context.profiles` (`ivar.json` v6 plus `.ivar/local.json`) except the implicit `all` becomes one agent named `ivar-<profile>`: `.claude/agents/ivar-<profile>.md` for Claude Code and `.codex/agents/ivar-<profile>.toml` for Codex. No schema field is added.
- **Precedence.** An agent's effective context is the intersection of its profile and the session's resolved profile. It only narrows the session and never widens it, as [ADR 0017](0017-profile-precedence-and-the-local-overlay.md) requires of every layer. `policy` is always included: each agent's instructions carry the `ivar:policy` blocks of `HALL.md`. A hall with no policy block is all policy and the hall root delivers it whole.
- **What an agent carries.** The tool restrictions the format supports natively, and a short description naming the profile. Claude Code: `disallowedTools` for denied MCP tools. Codex: `enabled_tools` / `disabled_tools` per server and `[[skills.config]]` entries disabling hidden hall skills. Anything the format cannot express is reported per agent as `context.agent_partial` with the reason, and the capability is `partial`: a server `allow` list and skills for Claude Code (its `skills` field preloads skills, it does not hide any), and instruction sources and ivar's tool groups for both.
- **Ownership.** ivar writes only `ivar-*` files that carry its `ivar:generated` marker line, and removes the ones whose profile is gone on the next materialisation. A user-written agent is never touched, including one named `ivar-*` without the marker: it is kept and reported `context.agent_conflict`. The files are written into the session's view dir, never the hall root, and the guard denies writes to them (`.claude/agents/**`, `.codex/agents/**`).
- **Trust.** Codex loads project config only from a trusted project. In an untrusted hall no Codex agent is written and stale ones are removed (`context.agent_not_applied`).
- **Unsupported.** OpenCode and OMP show `unsupported`, as does T3, whose hosted harness's agent dir is unverified. Nothing is written for them and `context.agent_unsupported` says so: isolation is never faked.
- Choosing which agent a task uses is out of scope here. A hidden tool is visibility, not permission: the guard stays the enforcement point.

### D8 — Selection never weakens the guard

Profiles, filters and native agents choose what a session sees. They add no permission and remove none, and the guard regression gate pins that with five tests (CTX-R054, CTX-N03). The gate is [`tests/unit/action/session/guard/context_selection.rs`](../../tests/unit/action/session/guard/context_selection.rs) and runs in `cargo test --all-features`:

- **A hidden tool does not change the guard.** The guard decides structured writes and holds no tool list. Under no profile, `lean` and `strict`, a call to a hidden MCP tool is allowed and recorded, and writes to the files ivar materialised (`.claude/settings.local.json`, `.claude/agents/**`) and outside the writable set are denied, identically each time.
- **`policy` is always delivered.** The hall root carries it under every profile, every native agent carries it, and the session's instruction file never repeats it. A separate test shows a profile that names the `policy` class does not resolve.
- **A layer never widens.** The server's own deny survives a profile that adds its own, a Claude Code profile `allow` is reported and nothing is written, and a Codex agent gets the overlap of its profile and the server's own `allow`, never more.
- **ivar changes only what it owns.** Materialising under every profile and both harnesses leaves every file of the hall root outside `.ivar/` byte for byte unchanged (user settings, MCP config, the guard wiring), and leaves a user-written agent in the view untouched.

## Compatibility

The CLI versions below came from local `--version` output. Both CLIs reported unauthenticated, and no local T3 installation or usable request capture was available. Each cell has one status:

- `verified`: the harness behaviour was confirmed at runtime at the version named.
- `partial`: ivar writes the native mechanism and tests cover its output, but the harness behaviour is documented or source-inspected only, or the mechanism covers only part of the capability. The reason is in the cell.
- `unsupported`: ivar writes nothing and reports it.
- `unknown`: not measured.

Only the guard row is `verified`, and only for ivar's own guard. No runtime trace of a harness has been captured; apart from the effect of Claude Code's `permissions.deny`, measured on 2.1.358, every harness-side claim below rests on documentation and version-matched source. What ivar writes is covered by unit tests, and the guard's behaviour by the gate in [D8](#d8--selection-never-weakens-the-guard).

| Capability | Claude Code | Codex | T3 + Claude Code | T3 + Codex | OpenCode / OMP |
| --- | --- | --- | --- | --- | --- |
| Tool search / deferred schemas | unknown (2.1.337, documented) | unknown (0.172.0, source inspected) | unknown (T3 and hosted harness versions unavailable) | unknown (T3 and hosted harness versions unavailable) | unknown (versions unmeasured, out of scope) |
| Instruction delivery ([D4](#d4--instruction-delivery)) | partial (2.1.337: root `CLAUDE.md` carries policy, the view dir the rest; parent-dir loading is documented, not runtime-verified) | partial (0.172.0: root `AGENTS.md` carries policy, the view dir the rest; root-to-cwd loading is source-described, not runtime-verified) | partial (as Claude Code; the hosted harness may load other files) | partial (as Codex; the hosted harness may load other files) | unsupported (versions unmeasured, out of scope: no filtering is claimed) |
| Skill filtering ([D5](#d5--skill-delivery)) | partial (2.1.337: view dir `.claude/skills` is ivar's and the root has none; user-level and plugin skills are external; not runtime-verified) | partial (0.172.0: view dir `.agents/skills` is ivar's and the root has none; user-level `~/.agents/skills` and plugin skills are external; not runtime-verified) | partial (as Claude Code; the hosted harness may read other skill dirs) | partial (as Codex; the hosted harness may read other skill dirs) | unsupported (versions unmeasured, out of scope: no filtering is claimed) |
| MCP tool filters ([D6](#d6--mcp-tool-filter-delivery)) | partial (2.1.358: `permissions.deny` hides the tool, measured; no allow-only mechanism, so a profile `allow` is refused) | partial (0.172.0: `enabled_tools` / `disabled_tools`; needs a trusted project; not runtime-verified) | unsupported (hosted harness config unverified) | unsupported (hosted harness config unverified) | unsupported (versions unmeasured, out of scope: `context.tool_filter_unsupported`) |
| Native agents ([D7](#d7--native-agents)) | partial (2.1.337: `.claude/agents/ivar-*.md`; allow lists, skills and instruction sources not expressible; not runtime-verified) | partial (0.172.0: `.codex/agents/ivar-*.toml`; instruction sources and tool groups not expressible; needs a trusted project; not runtime-verified) | unsupported (hosted harness agent dir unverified) | unsupported (hosted harness agent dir unverified) | unsupported (versions unmeasured, out of scope: no agent is written) |
| Guard unaffected by selection ([D8](#d8--selection-never-weakens-the-guard)) | verified (gate, ivar's own guard; the harness's behaviour is not involved) | verified (gate, as Claude Code) | unsupported (nothing is written, so nothing can weaken the guard; not exercised) | unsupported (as T3 + Claude Code) | unsupported (as T3 + Claude Code) |

### Claude Code standalone

Anthropic documents search as enabled by default on supported models and routes in this version. With deferral on, the first model context can carry names and server instructions for connected servers, plus full definitions for tools that load upfront. The request protocol can carry `defer_loading` fields, so model context alone cannot establish whether the first HTTP request carries full deferred schemas. That payload is unknown for this installation. Claude searches by name or description with `ToolSearch`, the result references the matching tool, and Claude can then invoke the named MCP tool through the harness. `ENABLE_TOOL_SEARCH=false` loads tools upfront, and unsupported routes and models can do the same. When search is active, a server's `alwaysLoad: false` can defer tools that declare `anthropic/alwaysLoad`. [Claude Code MCP documentation](https://code.claude.com/docs/en/mcp#scale-with-mcp-tool-search)

### Codex standalone

In 0.172.0, `codex features list` reports the old `tool_search` and `tool_search_always_defer_mcp_tools` flags as removed. The tagged implementation describes the first request on the client-side search path as carrying the `tool_search` declaration and discovery hints for sources, which can include namespace descriptions. Full schemas for deferred tools are supplied in a subsequent `tool_search_output` with namespaced definitions. The model can then invoke the namespaced tool, which Codex dispatches to the MCP server. Whether this path is active and the exact first payload depend on the selected model and route and remain unknown for the local installation. [Search declaration](https://github.com/openai/codex/blob/rust-v0.172.0/codex-rs/core/src/tools/handlers/tool_search_spec.rs) · [Search output](https://github.com/openai/codex/blob/rust-v0.172.0/codex-rs/core/src/tools/context.rs) · [MCP dispatch](https://github.com/openai/codex/blob/rust-v0.172.0/codex-rs/core/src/tools/handlers/mcp.rs)

### Hosted by T3

For T3 + Claude Code and T3 + Codex, activation, first-request contents and search-to-call behavior are each unknown. Standalone results provide hypotheses. The host may select a different harness build, model, route or config.

### Runtime verification

On a machine with existing provider authentication, use one local stdio MCP server that lists a benign marker tool with a distinctive input schema and returns a fixed marker on `tools/call`. For Claude Code, launch `ENABLE_TOOL_SEARCH=true claude --strict-mcp-config --mcp-config <mcp.json>` on a supported model and repeat in a fresh session with `ENABLE_TOOL_SEARCH=false`. For Codex, register the same server in a trusted project's `.codex/config.toml` and run `codex exec -C <project> -m <model> "<prompt>"` on the route being evaluated. Use a prompt that asks each harness to find and invoke the marker tool. Repeat from fresh T3 threads with each backend and record the T3 version and the version of the harness actually launched.

For each run, inspect a local request trace that exposes the payload structure and the server's list and call events. Record whether the first request includes names, namespace hints or complete definitions, whether those definitions are marked deferred, and where the search result supplies the schema before invocation. Record only names, sizes, event types and versions in the verification notes. A rollout showing a search and a call can verify that sequence. A capture with first-request fields is needed to verify the payload. Run `ivar context inspect --live-mcp --class tool_schema --json` against the same server configured in the hall and compare its catalog bytes with the request evidence.

## Consequences

- A deferred tool can remain discoverable and callable under the same guard checks while costing fewer initial model-context tokens. Discovery and later schema loads can add round trips and input tokens.
- Use the compatibility row to scope profile advice to the tested harness and route. The quality eval gates savings claims.
- Selection is visibility. Every layer only narrows, `policy` is always delivered, and the guard stays the enforcement point under every profile and agent ([D8](#d8--selection-never-weakens-the-guard)).
- The quality eval on the Gaio case is pending: it uses a private hall and a maintainer runs it locally ([evaluating context quality](../guides/context-eval.md)). Until it reports non-inferiority with a cost gain, no token saving is claimed.
