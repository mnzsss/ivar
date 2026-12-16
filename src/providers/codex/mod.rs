//! Codex (`codex`, the OpenAI Codex CLI) as a session provider.
//!
//! Every Codex behavior this module relies on was measured against
//! codex-cli 0.172.0 (installed from npm, driven with `codex mcp list --json`,
//! the app-server `hooks/list` and `skills/list` calls, and a mock Responses
//! server that makes a real `codex` fire its hooks). The facts, once:
//!
//! - **Project config** is `<project>/.codex/config.toml`. Codex loads it only
//!   when the project root — the nearest ancestor holding `.git` — is marked
//!   `trust_level = "trusted"` in `$CODEX_HOME/config.toml`. An untrusted or
//!   non-git root silently loads nothing, and `-c projects.…` cannot grant
//!   the trust: the user trusts the hall once, in Codex's own prompt.
//! - **MCP servers** are `[mcp_servers.<name>]` tables: `url` for streamable
//!   HTTP; `command`, `args` and an `env` table for stdio.
//! - **Hooks** load from `<project>/.codex/hooks.json` and from
//!   `[[hooks.<Event>]]` inline in `config.toml`, both in the Claude Code
//!   `{"hooks": {Event: [{matcher, hooks: [{type, command}]}]}}` shape.
//!   Events: `PreToolUse`, `PostToolUse`, `SessionStart`, `SessionEnd`,
//!   `UserPromptSubmit`, `Stop`, and others. A hook the user has not trusted
//!   (`hooks/list` reports `trustStatus: untrusted`) does not run, so
//!   Codex asks for review first. `--dangerously-bypass-hook-trust` skips
//!   that check for every hook, so `ivar session start` passes it only when
//!   `IVAR_CODEX_BYPASS_HOOK_TRUST=1` is set. Without it, [`trust::preflight`]
//!   refuses a launch whose hall or guard hook Codex does not trust (re-checked
//!   against codex-cli 0.173.0).
//! - **Config layers**: Codex reads `.codex/config.toml` and `hooks.json` from
//!   every dir between its cwd and the project root, the closest winning, so
//!   the guard denies those names anywhere but a promoted worktree
//!   (`Provider::layered_config_files`), and the view's own `.codex/` is
//!   read-only.
//! - **Skills** are scanned from `<project>/.agents/skills` (`skills/list`
//!   reports them with `scope: repo`).
//! - **Instructions** are `AGENTS.md`.
//! - **Custom prompts** are read from `$CODEX_HOME/prompts` only; Codex has
//!   no project-level slash commands, and that dir is shared by every hall,
//!   so ivar writes no `ivar-*` commands for Codex
//!   (`Provider::has_commands`); its workflows reach it as skills.
//! - **Login** to an MCP server is ivar's: every Codex entry runs `ivar mcp
//!   proxy`, so `codex mcp login` never runs; `codex mcp list --json` carries
//!   an `auth_status` per server.

pub mod capture;
pub mod guard;
pub mod hook;
pub mod launch;
pub mod mcp;
pub mod trust;
pub mod usage;
