//! The one name a task packet has when a writer reserves it.

/// The packet's stem: `tasks/01-implement.md`, `01-implement.md` and
/// `01-implement` all name `01-implement`.
///
/// Strips one leading `tasks/` and one trailing `.md`. What is left must be a
/// single path segment, so `..`, a nested directory, an absolute path or an
/// empty name is refused rather than naming some other packet.
///
/// # Errors
///
/// A description of what is wrong with `task`.
pub fn packet_stem(task: &str) -> Result<String, String> {
    let name = task.strip_prefix("tasks/").unwrap_or(task);
    let stem = name.strip_suffix(".md").unwrap_or(name);
    if stem.is_empty() || stem.starts_with('.') {
        return Err("a packet needs a name".to_owned());
    }
    if stem.contains(['/', '\\']) {
        return Err("a packet is one file directly under `tasks/`".to_owned());
    }
    if stem.chars().any(char::is_control) {
        return Err("a packet name has no control characters".to_owned());
    }
    Ok(stem.to_owned())
}
