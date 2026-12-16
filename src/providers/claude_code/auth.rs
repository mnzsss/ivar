//! Where Claude Code keeps its configuration.

use camino::Utf8PathBuf;

use crate::error::Failure;

/// Determine Claude Code configuration directory.
/// Uses `$CLAUDE_CONFIG_DIR` if set, otherwise `$HOME/.claude`.
pub(crate) fn config_dir() -> Result<Utf8PathBuf, Failure> {
    if let Ok(dir) = std::env::var("CLAUDE_CONFIG_DIR") {
        return Ok(Utf8PathBuf::from(dir));
    }
    let home = crate::providers::user_home()?;
    Ok(home.join(".claude"))
}
