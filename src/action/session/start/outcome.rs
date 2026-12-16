//! What `ivar session start` reports, as JSON and for a human.

use std::io;

use camino::Utf8PathBuf;

use crate::domain::name::FeatureName;
use crate::domain::provider::Provider;
use crate::error::WriteHuman;

/// Where a session's model requests are captured.
#[derive(Debug, Clone, serde::Serialize)]
pub struct CaptureOutcome {
    /// The directory the requests are written to.
    pub directory: Utf8PathBuf,
}

/// What `ivar session start` did — a summary, since the interactive part
/// ends when the user quits the TUI.
#[derive(Debug, Clone, serde::Serialize)]
pub struct StartOutcome {
    /// The session's view dir.
    pub view_dir: Utf8PathBuf,
    /// The feature this session is bound to. `None` for a discovery session.
    pub feature: Option<FeatureName>,
    /// The provider that ran.
    pub provider: Provider,
    /// The session id (a UUID, from the view dir's name).
    pub session_id: String,
    /// Whether the session was created detached (no provider launched).
    pub detached: bool,
    /// Command to launch provider under enforcement (set when detached).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_command: Option<String>,
    /// Whether T3 Code confirmed the session's thread. False when the open
    /// was not attempted or failed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub opened_in_host: bool,
    /// What a detached discovery session cannot do for memory (set when
    /// detached and bound to no feature).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_notice: Option<String>,
    /// Set when request capture is on for this session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture: Option<CaptureOutcome>,
}

impl WriteHuman for StartOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        let subject = match &self.feature {
            Some(feature) => format!("Session `{}` for feature `{feature}`", self.session_id),
            None => format!("Discovery session `{}`", self.session_id),
        };
        if self.opened_in_host {
            return writeln!(
                w,
                "{subject} opened in T3 Code. View dir: {}",
                self.view_dir
            );
        }
        // A non-detached T3 start always attempts the open, so reaching here
        // means it failed; nothing else is printed for such a session.
        if self.provider == Provider::T3 && !self.detached {
            return writeln!(
                w,
                "{subject} created, but not opened in T3 Code. View dir: {}\nOpen it with `ivar session connect {}`.",
                self.view_dir, self.session_id
            );
        }
        if self.detached {
            writeln!(
                w,
                "{subject} started detached (no provider launched). View dir: {}",
                self.view_dir
            )?;
            if let Some(cmd) = &self.launch_command {
                writeln!(w, "To launch provider under write guard:\n  {cmd}")?;
            }
            if let Some(notice) = &self.memory_notice {
                writeln!(w, "Note: {notice}")?;
            }
            if let Some(capture) = &self.capture {
                writeln!(
                    w,
                    "Request capture is on: the launch writes model requests to {}",
                    capture.directory
                )?;
            }
            Ok(())
        } else {
            writeln!(w, "{subject} ended. View dir: {}", self.view_dir)
        }
    }
}
