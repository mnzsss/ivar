<!-- Generated from clap by tests/static_checks/docs_reference.rs. Do not edit by hand: run
     `IVAR_UPDATE_DOCS=1 cargo test --test static_checks`. -->

# `ivar provider`

Manage providers


## `ivar provider list`

List the hall's providers and the default one


## `ivar provider add`

Register a new provider by name and materialise its config and skills. Codex loads the hall's `.codex/` only once you have trusted the hall, and runs a project hook only once you have trusted that hook as it is now, so a change to ivar's guard hook needs review again. Until both are trusted the guard would not run, so `ivar session start --provider codex` refuses with `harness.codex_project_untrusted` or `harness.codex_guard_untrusted`: run `codex` in the hall once and accept its prompts. A `.codex/config.toml` or `hooks.json` anywhere between the session and the hall root, which Codex would load over the hall's, refuses it too (`harness.codex_stray_config_layer`). `IVAR_CODEX_BYPASS_HOOK_TRUST=1` makes `ivar session start` launch Codex with `--dangerously-bypass-hook-trust` instead, which skips the trust check for every project hook, including your own and any that arrive with a cloned or pulled hall repo; it is off by default, so enable it only for halls whose repos you trust. Ivar marks the MCP servers it writes to `.codex/config.toml` with a `# managed by ivar (hall: <hall>)` comment, removes only those, and refuses to overwrite a server of yours under the same name.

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


### Codex project trust

For both direct Codex use and T3 with Codex, the hall root must be trusted in
`$CODEX_HOME/config.toml` (or `~/.codex/config.toml` when `CODEX_HOME` is unset).
Otherwise Codex does not load the hall's MCP servers or its guard and capture
hooks. Run `codex` in the hall and trust the folder when prompted, then run
`ivar doctor` to verify the project trust. Ivar never writes this user config.
Hook trust is separate: review and trust the hooks when Codex prompts for them.
