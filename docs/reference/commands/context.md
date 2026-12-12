<!-- Generated from clap by tests/static_checks/docs_reference.rs. Do not edit by hand: run
     `IVAR_UPDATE_DOCS=1 cargo test --test static_checks`. -->

# `ivar context`

Inspect the context agents receive: what it is and what it costs


## `ivar context inspect`

Show what context a session here will receive, what it costs and what ivar cannot see. Static by default. Only `--save` writes a snapshot. Tokens are always a range with the method that made them; bytes are exact. `--json` prints the `ivar.context.inspect/1` schema with every source.

| flag | value | default | description |
| --- | --- | --- | --- |
| `--detail` |  |  | List every source, not only the class totals |
| `--class` | `<class>` |  | Show one class and its sources: policy, instruction, skill, tool_schema, memory, injected or external |
| `--model` | `<model>` |  | Count tokens for this model (default: claude) |
| `--save` | `<name>` |  | Keep this inventory as a snapshot until you delete it |
| `--live-mcp` |  |  | Connect to each hall MCP server to measure its tool catalog |
| `--full` |  |  | Add absolute paths and full hashes to the export. Check it before sharing |


## `ivar context suggest`

Suggest context sources for a feature task packet

| argument | required | description |
| --- | --- | --- |
| `feature` | yes |  |
| `task` | yes |  |


## `ivar context profile`

Show the context profile a session here would use, and where each setting comes from. Layers apply hall, then `.ivar/local.json`; `--profile` chooses which profile resolves. Names the profile cites that the hall does not have are errors, as they are for `session start`.

| flag | value | default | description |
| --- | --- | --- | --- |
| `--profile` | `<name>` |  | Resolve this profile instead of the default |


## `ivar context diff`

Compare two context snapshots: sources added, removed and changed. Name a snapshot saved with `inspect --save`, or a session id for the snapshot taken when that session started. Bytes always compare; tokens counted with different methods or factors are `incomparable`.

| argument | required | description |
| --- | --- | --- |
| `before` | yes | The older snapshot |
| `after` | yes | The newer snapshot |


## `ivar context forget`

Delete what the context module stores. With no flag, delete all of it

| flag | value | default | description |
| --- | --- | --- | --- |
| `--snapshot` | `<name>` |  | Delete only this snapshot |
| `--telemetry` |  |  | Delete only telemetry |


## `ivar context report`

Report the tokens a session's requests used, as its harness logged them. Imports what is new in the Claude Code and Codex logs, then shows what was observed, cached, attributed to the inventory and what it cost. Prompts and outputs are never stored.

| argument | required | description |
| --- | --- | --- |
| `session` | no | An ivar or harness session id (default: the last one imported) |

