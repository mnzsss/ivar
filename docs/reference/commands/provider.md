<!-- Generated from clap by tests/static_checks/docs_reference.rs. Do not edit by hand: run
     `IVAR_UPDATE_DOCS=1 cargo test --test static_checks`. -->

# `ivar provider`

Manage providers


## `ivar provider list`

List the hall's providers and the default one


## `ivar provider add`

Register a new provider by name and materialise its config and skills. Codex runs a project hook only after you have trusted it, and `ivar sync` rewrites `.codex/hooks.json`, so ivar's hooks (the `PreToolUse` guard and memory capture) need review again after a change; until they are trusted, the guard does not run. `IVAR_CODEX_BYPASS_HOOK_TRUST=1` makes `ivar session start` launch Codex with `--dangerously-bypass-hook-trust`, which skips the trust check for every project hook, including your own and any that arrive with a cloned or pulled hall repo; it is off by default, so enable it only for halls whose repos you trust. Ivar marks the MCP servers it writes to `.codex/config.toml` with a `# managed by ivar (hall: <hall>)` comment and removes only those.

| argument | required | description |
| --- | --- | --- |
| `name` | yes | The provider's name (e.g. `claude-code`, `opencode`, `omp`, `codex`, `t3`) |


## `ivar provider remove`

Unregister a provider and tear down its hall config and skills

| argument | required | description |
| --- | --- | --- |
| `name` | yes | The provider's name (e.g. `claude-code`, `opencode`, `omp`, `codex`, `t3`) |

| flag | value | default | description |
| --- | --- | --- | --- |
| `--default` | `<DEFAULT>` |  | The provider to make the default. Required when removing the current default |


## `ivar provider default`

Make a registered provider the hall's default — the one `ivar session start` and `ivar mcp auth` use when none is named. Sessions already running keep their provider

| argument | required | description |
| --- | --- | --- |
| `name` | yes | The provider's name (e.g. `claude-code`, `opencode`, `omp`, `codex`, `t3`) |

