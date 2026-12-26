<!-- Generated from clap by tests/static_checks/docs_reference.rs. Do not edit by hand: run
     `IVAR_UPDATE_DOCS=1 cargo test --test static_checks`. -->

# `ivar mcp`

Authenticate the hall's declared MCP servers


## `ivar mcp add`

Declare an MCP server in `ivar.json` — HTTP (`--url`, or a known name: `figma`, `linear`, `slack`) or stdio (`--command`, its arguments after `--`) — and write it into every provider's MCP config. Adding a server already declared the same way changes nothing; the same name with a different definition is refused rather than overwritten. Prints the command to run next

| argument | required | description |
| --- | --- | --- |
| `name` | yes | The server's name in `ivar.json`'s `mcp` array. A known name (`figma`, `linear`, `slack`) fills in the URL |
| `args` | no | Arguments for `--command`, after `--` |

| flag | value | default | description |
| --- | --- | --- | --- |
| `--url` | `<URL>` |  | The server's HTTP URL. Required for names ivar does not know, unless `--command` declares a stdio server instead |
| `--command` | `<COMMAND>` |  | Declare a stdio (`local`) server spawned with this executable |


## `ivar mcp edit`

Replace a declared MCP server's definition — its HTTP URL or its stdio command — and rewrite every provider's MCP config. Changing the URL or the transport drops the server's OAuth registration and recorded `auth` and deletes the token ivar stored for it in the hall and this machine's OAuth client for it, so run `ivar mcp auth` again; an identical definition changes nothing and deletes nothing

| argument | required | description |
| --- | --- | --- |
| `name` | yes | The server's name, as declared in `ivar.json`'s `mcp` array |
| `args` | no | Arguments for `--command`, after `--` |

| flag | value | default | description |
| --- | --- | --- | --- |
| `--url` | `<URL>` |  | The server's new HTTP URL |
| `--command` | `<COMMAND>` |  | Make it a stdio (`local`) server spawned with this executable |


## `ivar mcp remove`

Remove a declared MCP server from `ivar.json` and from every provider's MCP config, delete the token ivar stored for it in the hall and this machine's OAuth client for it, and delete its client secret from `.ivar/secrets/mcp.env` unless another server still uses it. Tokens a provider stored in its own credential store are left there

| argument | required | description |
| --- | --- | --- |
| `name` | yes | The server's name, as declared in `ivar.json`'s `mcp` array |


## `ivar mcp auth`

Authenticate one MCP server, once per hall and machine. Every provider reaches every server through `ivar mcp proxy`, so no provider logs in by itself and `--provider` and `--all-providers` change nothing (the run says so). A stdio server needs no login. A server declared with a URL takes one login: ivar runs the OAuth flow itself, opens a browser once, keeps the token in `.ivar/secrets/mcp-tokens/` and writes every provider's MCP config again. A server that serves `initialize` with no challenge is logged in from the metadata at its well-known locations; with none there (no 200), a server with neither an `oauth` block nor `auth: oauth` needs no authentication and one with either fails (`flow.no_login_challenge`). A 429, a 5xx or a 200 that is not OAuth metadata is metadata ivar cannot read, never a sign that no login is needed. The client is this machine's, in `.ivar/secrets/mcp-clients/<server>.json` when it was registered for the server's current URL, else the `oauth` block in `ivar.json`, else Slack's partner client (a public client on loopback port 3118) for `mcp.slack.com`, else Figma's registrar, ivar's client metadata document or dynamic registration. A client issued with a secret is per machine: it stays in `mcp-clients/` and `ivar.json` records only `auth: oauth`; a public client is recorded as the server's `oauth` block. An `oauth` block whose secret is on this machine moves to `mcp-clients/` (and leaves `ivar.json`); one whose secret is not here makes ivar register a client for this machine. A server that refuses a client issued with a secret (`invalid_client`) gets a new registration and one retry. A server ivar finds no client for fails with `mcp.no_client`. A stored token that is still valid or can be refreshed opens no browser unless `--force` is given; a login that fails under `--all-providers` is reported as failed for every provider. A server with no OAuth login that takes `Authorization: Bearer <key>` gets its key with `--token-stdin`.

| argument | required | description |
| --- | --- | --- |
| `server` | yes | The server's name, as declared in `ivar.json`'s `mcp` array |

| flag | value | default | description |
| --- | --- | --- | --- |
| `--provider` | `<PROVIDER>` |  | Kept for compatibility; changes nothing: ivar keeps one login per server for every provider. Conflicts with `--all-providers` |
| `--all-providers` |  |  | Kept for compatibility; changes nothing but how a failed login is reported: as a failed run for every provider the hall lists instead of a refusal. Conflicts with `--provider` |
| `--force` |  |  | Log in even when a valid token is already stored |
| `--account-label` | `<ACCOUNT_LABEL>` |  | A display alias for the account used in this login: 1-32 characters of `[A-Za-z0-9_-]`. Needs an HTTP server, and `--force` or `--token-stdin` |
| `--token-stdin` |  |  | Read a fixed key from stdin (a pipe or a file, never a terminal), check it with one request to the server and store it with the hall's tokens, replacing any login or key, with no `--force`. A 401 or 403 stores nothing; any other answer but a 2xx, or none, stores it with a warning. HTTP servers only. Takes `--account-label` without `--force` |


## `ivar mcp status`

Report credential status across declared MCP servers and available providers. Every provider reaches every server through `ivar mcp proxy`, so each provider's row carries the state of the token ivar stores in the hall; a server that declares no login reads `not-required` unless a key or a token is stored for it, and a stdio server `not-applicable`

| argument | required | description |
| --- | --- | --- |
| `server` | no | The server's name, as declared in `ivar.json`'s `mcp` array. When omitted, reports all servers |

| flag | value | default | description |
| --- | --- | --- | --- |
| `--provider` | `<PROVIDER>` |  | The provider to inspect. Defaults to checking all available providers in the hall |
| `--live` |  |  | Kept for compatibility; changes nothing. No provider holds a token of its own for a hall server, so there is no provider CLI to ask |
| `--explain` |  |  | Explain each row: where the server is declared, the profile and account that apply, the transport, and the last outcome seen for the server (a success is never inferred from a saved credential). Reads local files only; makes no call |


## `ivar mcp proxy`

Serve one hall MCP server over stdio. This is the entry each provider's config holds for every server of `ivar.json`. A stdio server's command runs from the hall root with this process's stdin and stdout. For an HTTP server, forwards each JSON-RPC message with the token stored in `.ivar/secrets/mcp-tokens/`, refreshing it when needed, and never opens a browser: a server that declares a login and has no usable token gets an error naming `ivar mcp auth`; one that declares none is sent no `Authorization` header unless a key or a token is stored for it. Messages a server sends inside a response stream are forwarded; messages it would send outside one, on the standalone event stream, are not

| argument | required | description |
| --- | --- | --- |
| `server` | yes | A server in `ivar.json`'s `mcp` array, HTTP or stdio |

