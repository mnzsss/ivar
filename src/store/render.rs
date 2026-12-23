//! Renderers for skill materialisation.
//!
//! This module owns the I/O operations that turn a sync plan
//! [`Step`](crate::domain::skill_sync::Step) into actual filesystem changes,
//! with no side effects beyond what the step requests.
//!
//! # Contract
//!
//! - [`render`] — link a skill at its target path.
//! - [`remove`] — tear down a materialised skill at its target path.
//! - [`verify_status`] — inspect what is currently at a target path and
//!   return a [`MaterialStatus`]. Used by the planner before deciding
//!   which action to take.

use std::error::Error as StdError;

use camino::{Utf8Path, Utf8PathBuf};

use crate::domain::skill::RenderMode;
use crate::domain::skill_sync::MaterialStatus;
use crate::error::Failure;
use crate::infra::fs;

/// Everything that can go wrong during rendering.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A symlink operation failed.
    #[error("could not create symlink")]
    Symlink {
        link: Utf8PathBuf,
        target: Utf8PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// A removal operation failed.
    #[error("could not remove path")]
    Remove {
        path: Utf8PathBuf,
        #[source]
        source: std::io::Error,
    },
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match error {
            Error::Symlink {
                link,
                target,
                source,
            } => Failure::failed(
                "render.symlink_failed",
                format!("could not create symlink {link} -> {target}: {source}"),
            )
            .actual(source.to_string()),
            Error::Remove { path, source } => Failure::failed(
                "render.remove_failed",
                format!("could not remove {path}: {source}"),
            )
            .actual(source.to_string()),
        }
    }
}

/// The `io::Error` underlying an `fs::Error` — every variant with an I/O
/// source carries one. `NotUtf8` has none, so the message is used instead.
fn io_of(error: &fs::Error) -> std::io::Error {
    error
        .source()
        .and_then(|source| source.downcast_ref::<std::io::Error>())
        .map(|io| std::io::Error::new(io.kind(), io.to_string()))
        .unwrap_or_else(|| std::io::Error::other(error.to_string()))
}

/// Remove a skill materialisation at `step.target`.
///
/// Works for both symlink and copy targets — it removes whatever is at the
/// path without checking how it was created.
///
/// # Errors
///
/// Returns [`Error`] if the path cannot be removed.
pub fn remove(step: &crate::domain::skill_sync::Step) -> Result<(), Error> {
    fs::remove_path(&step.target).map_err(|e| {
        let io_error = io_of(&e);
        Error::Remove {
            path: step.target.clone(),
            source: io_error,
        }
    })?;
    Ok(())
}

/// Inspect what is at `path` and return the current [`MaterialStatus`].
///
/// This is the planner's eyes on disk: it answers "should I create, update,
/// or is everything fine?" without mutating anything.
///
/// In [`RenderMode::Copy`] mode, a real directory (not a symlink) is considered
/// [`MaterialStatus::Ok`], an absent path is [`MaterialStatus::Missing`], and
/// an existing symlink is [`MaterialStatus::NotLink`].
/// In [`RenderMode::Symlink`] mode, symlink targets are inspected and matched against
/// `expected_target`.
pub fn verify_status(
    path: &Utf8Path,
    expected_target: &Utf8Path,
    mode: RenderMode,
) -> MaterialStatus {
    // Check if path exists at all.
    if !fs::exists(path).unwrap_or(false) {
        return MaterialStatus::Missing;
    }

    if mode == RenderMode::Copy {
        return match fs::read_symlink(path) {
            Ok(fs::SymlinkTarget::NotASymlink) => MaterialStatus::Ok,
            Ok(fs::SymlinkTarget::Absent) => MaterialStatus::Missing,
            Ok(fs::SymlinkTarget::Target(_)) | Err(_) => MaterialStatus::NotLink,
        };
    }

    // Path exists — check if it's a symlink.
    let symlink_target = match fs::read_symlink(path) {
        Ok(target) => target,
        Err(_) => return MaterialStatus::NotLink,
    };

    match symlink_target {
        fs::SymlinkTarget::Absent => MaterialStatus::Missing,
        fs::SymlinkTarget::NotASymlink => MaterialStatus::NotLink,
        fs::SymlinkTarget::Target(link_target) => {
            // Symlink exists — check if it points to the right place.
            if link_target == *expected_target {
                MaterialStatus::Ok
            } else {
                // Check if the link is broken (target doesn't exist).
                if !fs::exists(&link_target).unwrap_or(false) {
                    MaterialStatus::BrokenSymlink
                } else {
                    MaterialStatus::WrongLink
                }
            }
        }
    }
}

/// Link the skill `step.source` at `step.target`, replacing a link that is
/// there. A real directory at the target is an error: the caller decides
/// whether it may go.
///
/// # Errors
///
/// Returns [`Error`] if the symlink cannot be created.
pub fn render(step: &crate::domain::skill_sync::Step) -> Result<(), Error> {
    // Ensure parent directory exists.
    if let Some(parent) = step.target.parent() {
        fs::ensure_dir(parent).map_err(|e| {
            let io_error = io_of(&e);
            Error::Symlink {
                link: step.target.clone(),
                target: step.source.clone(),
                source: io_error,
            }
        })?;
    }

    fs::replace_symlink(&step.source, &step.target).map_err(|e| {
        let io_error = io_of(&e);
        Error::Symlink {
            link: step.target.clone(),
            target: step.source.clone(),
            source: io_error,
        }
    })
}

#[cfg(test)]
#[path = "../../tests/unit/store/render.rs"]
mod tests;
