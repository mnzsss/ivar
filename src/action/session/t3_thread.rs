//! The title and bootstrap message for a session thread in the hall's T3 project.
//! The caller supplies the program used in the detached launch hint.

use camino::Utf8Path;

use crate::domain::name::{FeatureName, SessionId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ThreadSpec {
    pub title: String,
    pub message: String,
}

pub(crate) fn thread_spec(
    session_id: &SessionId,
    feature: Option<&FeatureName>,
    view_dir: &Utf8Path,
) -> ThreadSpec {
    let id = session_id.as_str();
    let (title, first_line) = match feature {
        Some(name) => (
            name.as_str().to_owned(),
            format!(
                "This thread works in ivar session {id} (feature `{}`).",
                name.as_str()
            ),
        ),
        None => (
            format!("discovery {}", id.get(..8).unwrap_or(id)),
            format!("This thread works in ivar discovery session {id}."),
        ),
    };
    let message = format!(
        "{first_line}\nSession path: {view_dir}\nRead {view_dir}/CLAUDE.md first and follow it. Write only with absolute paths under the session path; the write guard resolves the session from the target path. Do not run `ivar session connect` or `ivar session start`."
    );
    ThreadSpec { title, message }
}

pub(crate) fn detached_hint(program: &str, hall_root: &Utf8Path, spec: &ThreadSpec) -> String {
    let hall = shell_quote(hall_root.as_str());
    format!(
        "{program} app {hall} && {program} thread start {hall} {} --title {}",
        shell_quote(&spec.message),
        shell_quote(&spec.title)
    )
}

/// POSIX single-quoting, as `start::command::shell_quote`.
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/session/t3_thread.rs"]
mod tests;
