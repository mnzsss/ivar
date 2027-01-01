use std::io::{self, Read as _, Write as _};

use camino::Utf8PathBuf;

use crate::action::memory::brief::{brief_with_chat, record_shown_preferences};
use crate::action::memory::drain::epoch_secs_now;

/// Read only a bounded hook payload.
const MAX_BRIEF_PAYLOAD_BYTES: u64 = 64 * 1024;

pub(super) fn brief_event(provider: Option<&str>) {
    let mut bytes = Vec::new();
    let _ = io::stdin()
        .take(MAX_BRIEF_PAYLOAD_BYTES)
        .read_to_end(&mut bytes);
    let payload: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let payload_cwd = payload
        .get("cwd")
        .and_then(serde_json::Value::as_str)
        .map(Utf8PathBuf::from);
    let cwd = payload_cwd.unwrap_or_else(super::respond::current_dir);
    let non_empty = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let hall = non_empty("IVAR_HALL");
    let ambient = non_empty("IVAR_SESSION_ID");
    let now = i64::try_from(epoch_secs_now()).unwrap_or(i64::MAX);
    record_shown_preferences(&cwd, hall.as_deref(), ambient.as_deref(), &payload, now);
    let text = brief_with_chat(
        &cwd,
        hall.as_deref(),
        ambient.as_deref(),
        provider,
        now,
        super::notice::chat_enabled(),
    );
    let _ = io::stdout().write_all(text.as_bytes());
}

pub(super) fn is_brief_invocation(args: &[std::ffi::OsString]) -> bool {
    matches!(args, [_, memory, brief, ..] if memory == "memory" && brief == "brief")
}
