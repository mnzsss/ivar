//! Types for sessions and how they bind to features.
//!
//! A **Session** is live while its **View Dir** exists — liveness is a
//! filesystem fact, not a process one (see `store::layout`). What this module
//! holds is the session's *record*: which provider launched it, when, and
//! whether it is bound to a feature.
//!
//! # Discovery vs feature sessions
//!
//! A session starts as a **discovery session** (`feature: None`): every repo
//! is symlinked to its read-only default-branch worktree. Conversion binds it
//! to a feature exactly once — one-way, irreversible — and the View Dir moves
//! from `.ivar/sessions/<id>/` to `.ivar/features/<feature>/sessions/<id>/`.
//!
//! # What lives here
//!
//! [`SessionState`] — the record written to `state.json` inside the View Dir
//! (`provider`, `started_at`, optional feature binding). [`SessionRef`] — a
//! session located on disk: its id, where it lives (which implies its
//! feature), and its state. All pure, no I/O: reading and writing `state.json`
//! is `store::session`'s job, discovering sessions on disk is
//! `action::session::lookup`'s.

use serde::{Deserialize, Serialize};

use super::name::{FeatureName, SessionId};
use super::provider::Provider;

/// The schema version of `state.json`, stamped by `store::session`.
const CURRENT_VERSION: u32 = 1;

/// The scratch directory every session view dir carries, for an agent's
/// temporary and working files.
///
/// Dot-prefixed on purpose. `action::session::view::materialise` links every
/// manifest repo into the view dir under the repo's own name, and
/// `domain::name`'s repo validation has no reserved list — a repo named
/// `tmp` is legal. A leading dot puts the scratch dir out of that namespace,
/// the same way the provider config dir (`.claude/`, `.omp/`) already is.
///
/// Lives in `domain` because it is the one layer both `store::layout` (which
/// owns the path) and `harness::config::instructions` (which documents it)
/// may import.
pub const SCRATCH_DIR: &str = ".tmp";

/// One session's record: how it was launched and what it is bound to.
///
/// Written to `state.json` inside the session's View Dir — which is what lets
/// `session convert` preserve `provider` and `started_at` for free: the file
/// moves with the directory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionState {
    version: u32,
    /// The feature this session is bound to. `None` = a discovery session.
    pub feature: Option<FeatureName>,
    /// The provider that launched (or will launch) the session's agent.
    pub provider: Provider,
    /// When the session started, as an RFC 3339 timestamp. Fixed-width and
    /// zero-padded, so two timestamps sort lexically exactly as they sort
    /// chronologically — `lookup::most_recent` relies on that.
    pub started_at: String,
    /// When the session was bound to its feature — set by conversion, and by
    /// a session started directly on a feature. `None` for a discovery
    /// session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feature_bound_at: Option<String>,
    /// The context profile the session resolved to, when it is not the
    /// implicit `all`. Only `ivar session reconnect --profile` changes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Whether `session start --capture` asked for request capture. A request
    /// only: the launcher resolves capture again from `.ivar/local.json`, which
    /// is outside the view dir, and the view dir never chooses the upstream.
    /// Anything that is not a boolean reads as `false`.
    #[serde(
        default,
        skip_serializing_if = "std::ops::Not::not",
        deserialize_with = "lenient_bool"
    )]
    pub capture_requested: bool,
}

/// A boolean, or `false` for any other JSON value: a record that was edited
/// into something unreadable must not make the whole session unreadable.
fn lenient_bool<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    Ok(serde_json::Value::deserialize(deserializer)?
        .as_bool()
        .unwrap_or(false))
}

impl SessionState {
    /// A fresh discovery-session record: no feature, launched by `provider`
    /// at `started_at`.
    #[must_use]
    pub fn new(provider: Provider, started_at: impl Into<String>) -> Self {
        Self {
            version: CURRENT_VERSION,
            feature: None,
            provider,
            started_at: started_at.into(),
            feature_bound_at: None,
            profile: None,
            capture_requested: false,
        }
    }

    /// Bind this session to `feature`. Idempotent: re-binding an already-bound
    /// session is a no-op, so an interrupted conversion resumes cleanly.
    pub fn bind(&mut self, feature: FeatureName, bound_at: impl Into<String>) {
        if self.feature.is_none() {
            self.feature = Some(feature);
            self.feature_bound_at = Some(bound_at.into());
        }
    }

    /// Whether this is a discovery session (no feature bound).
    #[must_use]
    pub fn is_discovery(&self) -> bool {
        self.feature.is_none()
    }

    /// The provider that launched this session.
    #[must_use]
    pub fn provider(&self) -> Provider {
        self.provider
    }

    /// When the session started.
    #[must_use]
    pub fn started_at(&self) -> &str {
        &self.started_at
    }

    /// The bound feature, if any.
    #[must_use]
    pub fn feature(&self) -> Option<&FeatureName> {
        self.feature.as_ref()
    }

    /// When the session was bound to its feature, if it is bound.
    #[must_use]
    pub fn feature_bound_at(&self) -> Option<&str> {
        self.feature_bound_at.as_deref()
    }

    /// The context profile the session runs under; `None` is the implicit `all`.
    #[must_use]
    pub fn profile(&self) -> Option<&str> {
        self.profile.as_deref()
    }

    /// The schema version — always [`CURRENT_VERSION`] for a value built
    /// through [`Self::new`] or read by `store::session`.
    #[must_use]
    pub fn version(&self) -> u32 {
        self.version
    }
}

/// A session located on disk: its id, where it lives, and its state.
///
/// `feature` comes from the session's **location** — a View Dir under
/// `.features/<f>/sessions/` is a feature session, one under `.sessions/` is
/// a discovery session. Location is authoritative over whatever `state` says,
/// which can be absent (a View Dir that predates `state.json`) or stale (a
/// crash between the View Dir move and the state write during conversion).
#[derive(Debug, Clone, PartialEq)]
pub struct SessionRef {
    /// The session id — the View Dir's name.
    pub id: SessionId,
    /// The feature implied by the View Dir's location.
    pub feature: Option<FeatureName>,
    /// The View Dir itself — where this session lives on disk.
    pub view_dir: camino::Utf8PathBuf,
    /// The session's record, when one exists.
    pub state: Option<SessionState>,
}

/// The current time as an RFC 3339 UTC timestamp with nanosecond precision,
/// e.g. `2026-08-07T12:34:56.789012345Z`.
///
/// Fixed-width, zero-padded fields make two such timestamps compare
/// lexicographically exactly as they compare chronologically — which is why
/// `lookup::most_recent` sorts sessions by their `started_at` strings without
/// parsing them. Written here (rather than pulling in `chrono`) because it is
/// the one timestamp the crate needs, and the civil-from-days algorithm is
/// small and standard.
#[must_use]
pub fn rfc3339_now() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = i64::try_from(now.as_secs()).unwrap_or(i64::MAX);
    let nanos = now.subsec_nanos();
    rfc3339_from_parts(secs, nanos)
}

/// Formats an epoch second (f64) as an RFC 3339 UTC timestamp.
///
/// Subsecond precision is rounded to nanoseconds. Negative or non-finite inputs
/// clamp to the UNIX epoch (`1970-01-01T00:00:00.000000000Z`).
#[must_use]
pub fn rfc3339_from_epoch_secs(secs_f64: f64) -> String {
    if secs_f64.is_nan() || secs_f64.is_infinite() || secs_f64 < 0.0 {
        return "1970-01-01T00:00:00.000000000Z".to_owned();
    }
    let secs = clamp_f64_to_i64(secs_f64.floor());
    let subsec_nanos = clamp_f64_to_u32(((secs_f64 - secs_f64.floor()) * 1_000_000_000.0).round());
    rfc3339_from_parts(secs, subsec_nanos)
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "value is bounds-checked against i64::MAX above"
)]
fn clamp_f64_to_i64(value: f64) -> i64 {
    if value >= i64::MAX as f64 {
        i64::MAX
    } else {
        value as i64
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "value is bounds-checked against u32::MAX above"
)]
#[expect(
    clippy::cast_sign_loss,
    reason = "the round() result is already non-negative here"
)]
fn clamp_f64_to_u32(value: f64) -> u32 {
    if value >= u32::MAX as f64 {
        u32::MAX
    } else {
        value as u32
    }
}

#[must_use]
pub(crate) fn rfc3339_from_parts(secs: i64, nanos: u32) -> String {
    let days = secs.div_euclid(86_400);
    let seconds_of_day = secs.rem_euclid(86_400);
    let (hours, minutes, seconds) = (
        seconds_of_day / 3600,
        (seconds_of_day % 3600) / 60,
        seconds_of_day % 60,
    );
    let (year, month, day) = civil_from_days(days);

    format!("{year:04}-{month:02}-{day:02}T{hours:02}:{minutes:02}:{seconds:02}.{nanos:09}Z")
}

/// Whole epoch seconds of a UTC `YYYY-MM-DDTHH:MM:SS[.fraction]Z` timestamp,
/// the form [`rfc3339_now`] writes; any other offset is refused.
#[must_use]
pub fn epoch_secs_from_rfc3339(text: &str) -> Option<i64> {
    let (date, time) = text.strip_suffix('Z')?.split_once('T')?;
    let whole_seconds = time.split('.').next()?;
    let [year, month, day] = three_numbers(date, '-')?;
    let [hours, minutes, seconds] = three_numbers(whole_seconds, ':')?;
    Some(days_from_civil(year, month, day) * 86_400 + hours * 3600 + minutes * 60 + seconds)
}

/// Epoch seconds of a civil date and time read as UTC, the inverse of
/// [`utc_calendar_from_epoch_secs`].
#[must_use]
pub fn epoch_secs_from_civil(year: i64, month: i64, day: i64, hours: i64, minutes: i64) -> i64 {
    days_from_civil(year, month, day) * 86_400 + hours * 3600 + minutes * 60
}

/// `YYYY-MM-DD HH:MM:SS` of an epoch second, in UTC: the shape a systemd
/// `OnCalendar=` accepts once ` UTC` follows it.
#[must_use]
pub fn utc_calendar_from_epoch_secs(secs: i64) -> String {
    let seconds_of_day = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(secs.div_euclid(86_400));
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        seconds_of_day / 3600,
        (seconds_of_day % 3600) / 60,
        seconds_of_day % 60
    )
}

fn three_numbers(text: &str, separator: char) -> Option<[i64; 3]> {
    let mut parts = text.split(separator).map(|part| part.parse::<i64>().ok());
    let numbers = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(numbers)
}

/// The inverse of [`civil_from_days`], from the same Hinnant algorithms.
pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Days since 1970-01-01 to a civil (year, month, day), in UTC.
///
/// Howard Hinnant's `civil_from_days` algorithm — the standard, well-tested
/// way to do this without a date library.
pub(crate) fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    (
        if month <= 2 { year + 1 } else { year },
        u32::try_from(month).unwrap_or(u32::MAX),
        u32::try_from(day).unwrap_or(u32::MAX),
    )
}

#[cfg(test)]
#[path = "../../tests/unit/domain/session.rs"]
mod tests;
