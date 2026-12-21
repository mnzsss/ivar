//! Reading and saving `state.json` under its lock.

use camino::Utf8PathBuf;

use super::{CURRENT_VERSION, State};
use crate::error::{Failure, FixAction};
use crate::infra::fs;
use crate::store::layout::Layout;

fn state_path(layout: &Layout) -> Utf8PathBuf {
    layout.workflow_state_dir().join("state.json")
}

fn corrupt(path: &Utf8PathBuf, reason: &str) -> Failure {
    Failure::blocked(
        "workflow.state_unreadable",
        format!("the workflow routing state at {path} cannot be used"),
    )
    .expected(format!("a version {CURRENT_VERSION} routing state"))
    .actual(reason.to_owned())
    .fix(FixAction::unsafe_(
        "workflow.reset_state",
        format!(
            "Inspect {path}, confirm no writer child is live, then delete it: the cooldowns, \
             open attempts and writer reservations it holds are all lost, so a packet whose \
             writer is still running could be reserved again."
        ),
    ))
}

fn read_state(path: &Utf8PathBuf) -> Result<State, Failure> {
    let Some(text) = fs::read_text(path)? else {
        return Ok(State::default());
    };
    let state: State = serde_json::from_str(&text).map_err(|e| corrupt(path, &e.to_string()))?;
    if state.version != CURRENT_VERSION {
        return Err(corrupt(path, &format!("version {}", state.version)));
    }
    Ok(state)
}

/// The current Unix second.
#[must_use]
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Run `f` on the state at `now` under the exclusive lock, and save what it
/// changed. When `f` fails nothing is written. A state that cannot be read is
/// reported and left in place, never replaced.
///
/// `now` is the caller's: this entry point is for tests that pin the time.
/// Production code uses [`transact`], which reads the clock once the lock is
/// held.
///
/// # Errors
///
/// What `f` returns, or [`Failure`] when the lock, the state or the write fails.
pub fn transact_at<T>(
    layout: &Layout,
    now: u64,
    f: impl FnOnce(&mut State, u64) -> Result<T, Failure>,
) -> Result<T, Failure> {
    transact_with(layout, || now, f)
}

/// [`transact_at`] at the time the lock was taken.
///
/// The clock is read after the exclusive lock is held, not before it is asked
/// for: a feature rename holds the lock through remote Git operations, and a
/// transaction that waited for it must not record a cooldown or a probe expiry
/// from a time that has already passed.
///
/// # Errors
///
/// As [`transact_at`].
pub fn transact<T>(
    layout: &Layout,
    f: impl FnOnce(&mut State, u64) -> Result<T, Failure>,
) -> Result<T, Failure> {
    transact_with(layout, unix_now, f)
}

fn transact_with<T>(
    layout: &Layout,
    clock: impl FnOnce() -> u64,
    f: impl FnOnce(&mut State, u64) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let dir = layout.workflow_state_dir();
    fs::ensure_dir(&dir)?;
    let _lock = fs::lock_exclusive(&dir.join("state.lock"))?;
    let now = clock();
    let path = state_path(layout);
    let mut state = read_state(&path)?;
    state.prune(now);
    let value = f(&mut state, now)?;
    let json = serde_json::to_vec_pretty(&state)
        .map_err(|e| Failure::failed("workflow.state_write_failed", e.to_string()))?;
    fs::write_atomic(&path, &json)?;
    Ok(value)
}

/// Look at the state without changing it: `f` sees what is still live at the
/// current time, and nothing is written. A hall with no state yet reads as an
/// empty one, and no file is created.
///
/// # Errors
///
/// [`Failure`] when the lock or the state cannot be read.
pub fn read<T>(layout: &Layout, f: impl FnOnce(&State) -> T) -> Result<T, Failure> {
    let dir = layout.workflow_state_dir();
    if !fs::is_dir(&dir)? {
        return Ok(f(&State::default()));
    }
    let _lock = fs::lock_exclusive(&dir.join("state.lock"))?;
    let mut state = read_state(&state_path(layout))?;
    state.prune(unix_now());
    Ok(f(&state))
}

/// The routing state, held under its lock for as long as this value lives.
///
/// A step that must keep every reservation out while it changes something the
/// reservations are keyed by (a feature's name) takes the state here instead of
/// reading it and letting the lock go. Nothing else is written, and no other
/// `ivar` process reads or changes the state until it is dropped, so a caller
/// must not call [`read`] or [`transact`] meanwhile: they wait on the same lock.
#[derive(Debug)]
pub struct Held {
    state: State,
    _lock: std::fs::File,
}

impl Held {
    /// Every writer `feature` holds that has not been reported, oldest first.
    #[must_use]
    pub fn open_writers(&self, feature: &str) -> Vec<super::OpenWriter> {
        self.state.open_writers(feature)
    }
}

/// Take the routing state's lock and keep it, creating the state directory
/// when the hall has none yet so that a reservation cannot slip in unseen.
///
/// # Errors
///
/// [`Failure`] when the lock or the state cannot be read.
pub fn hold(layout: &Layout) -> Result<Held, Failure> {
    let dir = layout.workflow_state_dir();
    fs::ensure_dir(&dir)?;
    let lock = fs::lock_exclusive(&dir.join("state.lock"))?;
    let mut state = read_state(&state_path(layout))?;
    state.prune(unix_now());
    Ok(Held { state, _lock: lock })
}
