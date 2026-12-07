//! T3 hosts Claude Code or Codex (through `codex app-server`). Either writes
//! its own logs as it would alone, so usage import reads those.

pub mod host;
pub mod launch;

#[cfg(test)]
#[path = "../../../tests/unit/providers/t3.rs"]
mod tests;
