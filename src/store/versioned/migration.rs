//! The migration chain: its steps, the version stamp, and the chain's invariants.

/// The function a [`Migration`] runs: transform the raw value forward one
/// step. Returns `Err` with a human-readable reason if the input does not have
/// the shape this step expects.
pub type MigrateFn = fn(serde_json::Value) -> Result<serde_json::Value, String>;

/// One step of a migration chain, from `from_version` to `to_version`.
///
/// Operates on [`serde_json::Value`] rather than any particular `T`, because a
/// step generally runs on data that does not parse as the *current* shape
/// yet — that mismatch is exactly why the step exists.
#[derive(Debug, Clone, Copy)]
pub struct Migration {
    pub(super) from_version: u32,
    pub(super) to_version: u32,
    pub(super) migrate: MigrateFn,
}

impl Migration {
    /// A migration step. Chain-level invariants (contiguous, ends at the
    /// store's `current`) are checked by [`Store::new`], not here — a
    /// single `Migration` has nothing to check in isolation beyond what its
    /// type already guarantees.
    #[must_use]
    pub fn new(from_version: u32, to_version: u32, migrate: MigrateFn) -> Self {
        Self {
            from_version,
            to_version,
            migrate,
        }
    }
}

/// Read the schema version out of a raw JSON value. A missing `version` field,
/// or one that is not a JSON number, is version 0 — unversioned data predates
/// versioning, and that is not an error.
#[must_use]
pub fn detect_version(value: &serde_json::Value) -> u32 {
    value
        .as_object()
        .and_then(|object| object.get("version"))
        .and_then(serde_json::Value::as_u64)
        .and_then(|version| u32::try_from(version).ok())
        .unwrap_or(0)
}

/// Set `version` on a JSON object value to `version`. A no-op on anything that
/// is not an object (there should be nothing else by the time this is called,
/// since every migration and every `T` this module handles is object-shaped).
pub(super) fn stamp_version(value: &mut serde_json::Value, version: u32) {
    if let serde_json::Value::Object(map) = value {
        map.insert("version".to_owned(), serde_json::Value::from(version));
    }
}

/// Panics — this is a programmer error, not a runtime one — unless `migrations`
/// is contiguous (every step advances, no gaps, no overlaps) and its last step
/// lands exactly on `current`. An empty chain never violates any of this; see
/// the module doc comment on why that is `ivar.json`'s own case, not an
/// oversight.
///
/// The chain's *start* is deliberately not fixed at v0: a format's first
/// public version may be 1 (like `ivar.json`), and then the chain begins at
/// its earliest supported version and v0 is simply unreachable — a file with
/// no `version` field is refused by [`Store::has_migration_path`], not
/// adopted.
pub(super) fn assert_chain_valid(migrations: &[Migration], current: u32) {
    for (previous, next) in migrations.iter().zip(migrations.iter().skip(1)) {
        assert!(
            previous.from_version < previous.to_version,
            "migration step does not advance: v{} → v{}",
            previous.from_version,
            previous.to_version
        );
        assert_eq!(
            next.from_version, previous.to_version,
            "migration chain has a gap or overlap: v{} does not connect to v{}",
            previous.to_version, next.from_version
        );
    }

    if let Some(last) = migrations.last() {
        assert!(
            last.from_version < last.to_version,
            "migration step does not advance: v{} → v{}",
            last.from_version,
            last.to_version
        );
        assert_eq!(
            last.to_version, current,
            "migration chain ends at v{}, but the store's current version is v{current}",
            last.to_version
        );
    }
}

/// What migration would happen to a file, without touching it.
///
/// Returned by [`Store::inspect`], which is deliberately the one operation on
/// [`Store`] that never fails on a too-new file — that is what makes it safe
/// for `doctor` and the migrate command to run on data `read` would refuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inspection {
    /// The file is already at the store's current version.
    Current,
    /// The file is older than the store's current version; a migration would
    /// advance `detected` to `current`.
    NeedsMigration { detected: u32, current: u32 },
    /// The file is newer than the store's current version. [`Store::read`] and
    /// [`Store::write`] would refuse this outright; `inspect` only reports it.
    TooNew { detected: u32, current: u32 },
}
