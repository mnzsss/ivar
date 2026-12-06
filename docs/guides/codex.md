# Codex project trust

For both direct Codex use and T3 with Codex, the hall root must be trusted in
`$CODEX_HOME/config.toml` (or `~/.codex/config.toml` when `CODEX_HOME` is unset).
Otherwise Codex does not load the hall's MCP servers or its guard and capture
hooks. Run `codex` in the hall and trust the folder when prompted, then run
`ivar doctor` to verify the project trust. Ivar never writes this user config.
Hook trust is separate: review and trust the hooks when Codex prompts for them.
