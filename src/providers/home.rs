//! The user's home directory, which several providers keep their state under.

use camino::Utf8PathBuf;

use crate::error::{Failure, FixAction};

/// Resolves user home directory from `HOME` (or `USERPROFILE` on Windows).
///
/// # Errors
///
/// Returns [`Failure`] if no home directory variable resolves to an
/// absolute path.
pub fn user_home_from(
    home: Option<String>,
    userprofile: Option<String>,
    os: &str,
) -> Result<Utf8PathBuf, Failure> {
    if let Some(path) = home.filter(|h| !h.is_empty()) {
        let p = Utf8PathBuf::from(path);
        if p.is_absolute() {
            return Ok(p);
        }
    }
    if os == "windows"
        && let Some(path) = userprofile.filter(|u| !u.is_empty())
    {
        let p = Utf8PathBuf::from(&path);
        // On Windows (or cross-platform test), path starting with "C:\" or "\" or "/" is absolute
        if p.is_absolute() || path.chars().nth(1) == Some(':') {
            return Ok(p);
        }
    }
    Err(
        Failure::failed("fs.user_home", "could not resolve user home directory")
            .expected("$HOME (or on Windows, %USERPROFILE%) set to an absolute path")
            .actual("no home directory variable resolved to an absolute path")
            .fix(FixAction::safe(
                "fs.set_home",
                "Set $HOME or %USERPROFILE% to an absolute path.",
            )),
    )
}

/// Resolves the user's home directory from the live process environment.
///
/// # Errors
///
/// Returns [`Failure`] if no home directory variable resolves to an absolute path.
pub fn user_home() -> Result<Utf8PathBuf, Failure> {
    user_home_from(
        std::env::var("HOME").ok(),
        std::env::var("USERPROFILE").ok(),
        std::env::consts::OS,
    )
}
