//! The title and bootstrap message for a session thread in the hall's T3 project.
//! The caller supplies the program used in the detached launch hint.

use std::fmt::Write as _;

use camino::Utf8Path;

use super::start::shell_quote;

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
    let mut message = format!(
        "{first_line}\nSession path: {view_dir}\nRead {view_dir}/CLAUDE.md first and follow it. Write only with absolute paths under the session path; the write guard resolves the session from the target path. Do not run `ivar session connect` or `ivar session start`."
    );
    if let Some(name) = feature {
        let name = name.as_str();
        // Writing to a `String` cannot fail.
        let _ = write!(
            message,
            " Another thread may already coordinate the run of this feature. Before you resume the run or dispatch a packet, run `ivar feature execute status {name}` and `ivar workflow writers {name}`. If there is an active run that this thread did not start, stop and ask the person who continues."
        );
    }
    ThreadSpec { title, message }
}

pub(crate) fn detached_hint(program: &str, hall_root: &Utf8Path, spec: &ThreadSpec) -> String {
    let hall = shell_quote(hall_root.as_str());
    format!(
        "{program} app {hall} && {program} thread start --title {} -- {hall} {}",
        shell_quote(&spec.title),
        shell_quote(&spec.message)
    )
}

#[cfg(test)]
#[path = "../../../tests/unit/action/session/t3_thread.rs"]
mod tests;
