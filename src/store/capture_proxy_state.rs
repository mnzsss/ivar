//! The hall capture proxy's state file, `.ivar/context/capture-proxy.json`.
//!
//! Written by `ivar context capture serve`, read by `on`, `off`, `status`, the
//! purge at `session start` and the doctor. The URL carries the proxy's token,
//! so the file is owner-only.

use serde::{Deserialize, Serialize};

use crate::error::Failure;
use crate::infra::fs;
use crate::store::layout::Layout;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyState {
    pub proxy_id: String,
    pub pid: u32,
    pub pid_start: Option<String>,
    pub port: u16,
    /// `http://127.0.0.1:<port>/<token>`. Never print it.
    pub base_url: String,
    pub started_at: String,
}

impl ProxyState {
    /// Whether the proxy process is still the one that wrote this state.
    #[must_use]
    pub fn is_alive(&self) -> bool {
        crate::infra::proc::is_alive(self.pid, self.pid_start.as_deref())
    }
}

/// The stored state, `None` when there is none.
///
/// # Errors
///
/// Returns [`Failure`] if the file cannot be read or does not parse.
pub fn read(layout: &Layout) -> Result<Option<ProxyState>, Failure> {
    let path = layout.capture_proxy_state();
    let Some(text) = fs::read_text(&path)? else {
        return Ok(None);
    };
    // The serde message may quote the URL, so only the position goes out.
    serde_json::from_str(&text).map(Some).map_err(|error| {
        Failure::blocked(
            "context.capture_state_unreadable",
            format!("could not parse {path}"),
        )
        .actual(format!(
            "invalid JSON at line {} column {}",
            error.line(),
            error.column()
        ))
    })
}

/// Replace the state, owner-only.
///
/// # Errors
///
/// Returns [`Failure`] if the file cannot be written.
pub fn write(layout: &Layout, state: &ProxyState) -> Result<(), Failure> {
    let path = layout.capture_proxy_state();
    let json = serde_json::to_vec_pretty(state).map_err(|_| {
        Failure::failed(
            "context.capture_state_unserialisable",
            format!("could not serialise {path}"),
        )
    })?;
    fs::write_sensitive_atomic(&path, &json)?;
    Ok(())
}

/// Delete the state; `true` when a file was deleted.
///
/// # Errors
///
/// Returns [`Failure`] if the file exists and cannot be removed.
pub fn remove(layout: &Layout) -> Result<bool, Failure> {
    let path = layout.capture_proxy_state();
    if !fs::exists(&path)? {
        return Ok(false);
    }
    fs::remove_file(&path)?;
    Ok(true)
}

#[cfg(test)]
#[path = "../../tests/unit/store/capture_proxy_state.rs"]
mod tests;
