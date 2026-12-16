//! The non-blocking update notice check.

use std::io;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};

use super::cache::{self, CacheEntry};
use crate::domain::upgrade::{
    NoticeContext, Version, is_stale, notice_enabled, notice_line, tag_from_location,
};
use crate::infra::release::{GithubRelease, LatestRelease};

/// Maximum time to wait on background release check during shutdown.
pub const NOTICE_BUDGET: Duration = Duration::from_millis(800);

/// An in-flight or completed update notice check.
#[derive(Debug)]
pub struct Notice {
    line: Option<String>,
    pending: Option<Receiver<()>>,
    deadline: Instant,
}

const BUILD_VERSION: &str = env!("IVAR_BUILD_VERSION");

/// The running build's version parsed into domain `Version`, or `None` if unparseable.
pub fn current_version() -> Option<Version> {
    Version::parse(BUILD_VERSION)
}

/// Whether this binary was built from a local checkout rather than released.
pub fn is_dev_build() -> bool {
    BUILD_VERSION.contains("-dev+")
}

/// Whether a released build is running.
#[must_use]
pub fn release_build() -> bool {
    !cfg!(debug_assertions)
        && !is_dev_build()
        && current_version().is_some_and(|v| v.to_string() != "0.0.0")
}

/// Whether an interactive agent chat may be offered an update: not opted
/// out, not CI, and a released build. The terminal and its TTY play no part.
#[must_use]
pub fn chat_enabled() -> bool {
    !std::env::var_os("IVAR_NO_UPDATE_CHECK").is_some_and(|v| !v.is_empty())
        && std::env::var_os("CI").is_none()
        && release_build()
}

impl Notice {
    fn off() -> Self {
        Self {
            line: None,
            pending: None,
            deadline: Instant::now(),
        }
    }

    /// Start the update notice check for the current process.
    pub fn start(ctx: &NoticeContext) -> Self {
        match current_version() {
            Some(current) => Self::start_with(
                ctx,
                GithubRelease,
                cache::cache_path(),
                cache::now_secs(),
                current,
                NOTICE_BUDGET,
            ),
            None => Self::off(),
        }
    }

    /// Start the update notice check with injected dependencies.
    pub fn start_with<S: LatestRelease + Send + 'static>(
        ctx: &NoticeContext,
        source: S,
        cache: Option<Utf8PathBuf>,
        now: u64,
        current: Version,
        budget: Duration,
    ) -> Self {
        if !notice_enabled(ctx) {
            return Self::off();
        }
        let Some(path) = cache else {
            return Self::off();
        };
        let (known, pending, deadline) = refresh(source, &path, now, budget);
        Self {
            line: known.and_then(|latest| notice_line(current, latest)),
            pending,
            deadline,
        }
    }

    /// Finish the check, waiting up to the deadline if a background check is pending,
    /// and write the notice line to `stderr` if applicable.
    pub fn finish(self, stderr: &mut impl io::Write) {
        if let Some(rx) = self.pending {
            let _ = rx.recv_timeout(self.deadline.saturating_duration_since(Instant::now()));
        }
        if let Some(line) = self.line {
            let _ = writeln!(stderr, "{line}");
        }
    }
}

/// Reserve the check interval under the cache guard and, when this process
/// won it, query the release redirect in the background. Returns the latest
/// valid version known before the query, the receiver signalled once the
/// result is published (or the query gave up), and the deadline.
///
/// The guard is never held across the network. A busy guard or an
/// unwritable cache means no query: the known version is all there is.
pub(super) fn refresh<S: LatestRelease + Send + 'static>(
    source: S,
    path: &Utf8Path,
    now: u64,
    budget: Duration,
) -> (Option<Version>, Option<Receiver<()>>, Instant) {
    let deadline = Instant::now() + budget;
    let known_of = |entry: &Option<CacheEntry>| {
        entry
            .as_ref()
            .and_then(|e| e.latest_version.as_deref())
            .and_then(Version::parse)
    };
    let entry = cache::read(path);
    let known = known_of(&entry);
    if !is_stale(entry.as_ref().map(|e| e.last_checked_at), now) {
        return (known, None, deadline);
    }
    let Some(guard) = cache::acquire(path) else {
        return (known, None, deadline);
    };
    // Re-read under the guard: another process may have just reserved.
    let entry = cache::read(path);
    let known = known_of(&entry);
    if !is_stale(entry.as_ref().map(|e| e.last_checked_at), now) {
        return (known, None, deadline);
    }
    // Claim the interval before touching the network: a failing or
    // sandboxed check must not retry on every command.
    let claim = CacheEntry {
        last_checked_at: now,
        latest_version: entry.and_then(|e| e.latest_version),
    };
    if !cache::write(path, &claim) {
        return (known, None, deadline);
    }
    drop(guard);
    let (tx, rx) = mpsc::channel();
    let path = path.to_path_buf();
    thread::spawn(move || {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let latest = (!remaining.is_zero())
            .then(|| source.latest_location(remaining).ok())
            .flatten()
            .and_then(|location| tag_from_location(&location));
        if let Some(latest) = latest
            && let Some(_guard) = cache::acquire_wait(&path)
            && cache::read(&path).is_none_or(|e| e.last_checked_at <= claim.last_checked_at)
        {
            let _ = cache::write(
                &path,
                &CacheEntry {
                    last_checked_at: now,
                    latest_version: Some(latest.to_string()),
                },
            );
        }
        let _ = tx.send(());
    });
    (known, Some(rx), deadline)
}

#[cfg(test)]
#[path = "../../../tests/unit/action/upgrade/notice.rs"]
mod tests;
