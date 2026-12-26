//! Browser launching boundary.
//!
//! Spawns the platform's default web browser to open an external URL.

use crate::infra::proc;

/// Constructs the platform opener [`proc::Command`] for `url`.
#[must_use]
pub fn opener(url: &str) -> proc::Command {
    #[cfg(target_os = "macos")]
    let command = proc::Command::new("open").arg(url);

    #[cfg(target_os = "windows")]
    let command = proc::Command::new("cmd").args(["/c", "start", "", url]);

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let command = proc::Command::new("xdg-open").arg(url);

    command
}

/// Why [`open`] opened nothing.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The opener would hand any other scheme to whatever handles it.
    #[error("not an http or https address")]
    NotAWebPage,
    #[error(transparent)]
    Spawn(#[from] proc::Error),
}

/// Open `url` in the system default browser via background process detachment.
///
/// # Errors
///
/// Returns [`Error`] if `url` is not an `http` or `https` address, or the
/// platform opener command cannot be spawned.
pub fn open(url: &str) -> Result<(), Error> {
    let web = url.split_once("://").is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    });
    if !web {
        return Err(Error::NotAWebPage);
    }
    let command = opener(url);
    Ok(proc::detach(&command)?)
}

#[cfg(test)]
#[path = "../../tests/unit/infra/browser.rs"]
mod tests;
