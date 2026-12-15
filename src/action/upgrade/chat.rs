//! The update offer for interactive agent chats: a shared release check and
//! the per-version "later" / "ignore" choices. Never installs anything.

use std::io;
use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use super::cache;
use super::notice::{NOTICE_BUDGET, current_version, refresh};
use crate::domain::upgrade::Version;
use crate::error::{Failure, Outcome, Report, WriteHuman};
use crate::infra::fs;
use crate::infra::release::{GithubRelease, LatestRelease};

const SNOOZE_SECS: u64 = 86_400;
const PREFERENCE_FILE: &str = "chat-upgrade.json";

/// An internal `upgrade-notice` operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// Report whether to offer an update.
    Check,
    /// Postpone the offer for `version`.
    Later {
        /// The offered version.
        version: String,
    },
    /// Stop offering `version`.
    Ignore {
        /// The offered version.
        version: String,
    },
}

/// What an operation reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Reply {
    /// Nothing to offer.
    Quiet,
    /// A newer stable release should be offered.
    Available {
        /// Installed version.
        current: Version,
        /// Newest known release.
        latest: Version,
    },
    /// A choice was recorded.
    Saved {
        /// The version the choice applies to.
        version: Version,
        /// Unix second the postponement ends; `null` when ignored.
        until: Option<u64>,
    },
}

impl WriteHuman for Reply {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        match self {
            Self::Quiet => Ok(()),
            Self::Available { current, latest } => {
                writeln!(w, "ivar {latest} is available (you have {current})")
            }
            Self::Saved {
                version,
                until: None,
            } => writeln!(w, "ignoring ivar {version}"),
            Self::Saved {
                version,
                until: Some(until),
            } => writeln!(w, "reminding about ivar {version} after {until}"),
        }
    }
}

/// Parser for a version argument: three plain decimal numbers, nothing else.
///
/// # Errors
///
/// Returns the message clap shows when `s` is not canonical.
pub fn canonical_argument(s: &str) -> Result<String, String> {
    canonical(s)
        .map(|_| s.to_owned())
        .ok_or_else(|| format!("`{s}` is not a version like 1.2.3"))
}

fn canonical(s: &str) -> Option<Version> {
    Version::parse(s).filter(|v| v.to_string() == s)
}

fn write_error() -> Failure {
    Failure::failed("upgrade.notice_write", "could not save update choice")
}

fn stale_error() -> Failure {
    Failure::blocked("upgrade.notice_stale", "update offer changed")
}

/// Run an operation against the real cache, clock and release redirect.
///
/// # Errors
///
/// `upgrade.notice_stale` when the version is not the one on offer;
/// `upgrade.notice_write` when the choice cannot be saved.
pub fn run(input: Input, enabled: bool) -> Outcome<Reply> {
    match current_version() {
        Some(current) => run_with(
            input,
            enabled,
            GithubRelease,
            cache::cache_path(),
            cache::now_secs(),
            current,
            NOTICE_BUDGET,
        ),
        None if matches!(input, Input::Check) => Ok(Report::new(Reply::Quiet)),
        None => Err(stale_error()),
    }
}

/// [`run`] with injected dependencies.
///
/// # Errors
///
/// As [`run`].
pub(crate) fn run_with<S: LatestRelease + Send + 'static>(
    input: Input,
    enabled: bool,
    source: S,
    path: Option<Utf8PathBuf>,
    now: u64,
    current: Version,
    budget: Duration,
) -> Outcome<Reply> {
    let (version, later) = match input {
        Input::Check => {
            let reply = check_with(enabled, source, path, now, current, budget)
                .map_or(Reply::Quiet, |latest| Reply::Available { current, latest });
            return Ok(Report::new(reply));
        }
        Input::Later { version } => (version, true),
        Input::Ignore { version } => (version, false),
    };
    let version = canonical(&version).ok_or_else(stale_error)?;
    let path = path.ok_or_else(write_error)?;
    let until = save_with(&path, current, version, now, later)?;
    Ok(Report::new(Reply::Saved { version, until }))
}

/// The version to offer, if any. Silent (`None`) on every failure.
pub(crate) fn check_with<S: LatestRelease + Send + 'static>(
    enabled: bool,
    source: S,
    path: Option<Utf8PathBuf>,
    now: u64,
    current: Version,
    budget: Duration,
) -> Option<Version> {
    if !enabled {
        return None;
    }
    let path = path?;
    let (_, pending, deadline) = refresh(source, &path, now, budget);
    if let Some(rx) = pending {
        let _ = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()));
    }
    let raw = cache::read(&path)?.latest_version?;
    let latest = Version::parse(&raw)?;
    (latest.to_string() == raw && latest > current && !suppressed(&path, latest, now))
        .then_some(latest)
}

/// Record a choice for `version`, which must be the version last seen on offer.
/// Returns the postponement end for `later`, `None` for ignore.
pub(crate) fn save_with(
    path: &Utf8Path,
    current: Version,
    version: Version,
    now: u64,
    later: bool,
) -> Result<Option<u64>, Failure> {
    let _guard = cache::acquire_wait(path).ok_or_else(write_error)?;
    let known = cache::read(path).and_then(|e| e.latest_version);
    if version <= current || known != Some(version.to_string()) {
        return Err(stale_error());
    }
    let until = later.then(|| now.saturating_add(SNOOZE_SECS));
    let bytes = serde_json::to_vec(&serde_json::json!({"version": version, "until": until}))
        .map_err(|_| write_error())?;
    fs::write_atomic(&path.with_file_name(PREFERENCE_FILE), &bytes).map_err(|_| write_error())?;
    Ok(until)
}

fn suppressed(path: &Utf8Path, latest: Version, now: u64) -> bool {
    let Some(text) = fs::read_text(&path.with_file_name(PREFERENCE_FILE))
        .ok()
        .flatten()
    else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    v.get("version").and_then(serde_json::Value::as_str) == Some(latest.to_string().as_str())
        && v.get("until")
            .is_some_and(|t| t.is_null() || t.as_u64().is_some_and(|end| now < end))
}
