//! Feature state on disk: `features/<name>/feature.json`.
//!
//! One file per feature, under the feature's directory, written through the
//! versioned [`Store`] with [`Policy::Local`] — this is derived local state
//! (a teammate's clone has no reason to carry another team's feature
//! worktrees), so a read that migrates persists the migrated form, silently.
//!
//! `Feature` itself carries its `version` field, the same way `Manifest`
//! does; the store stamps it on write and the type declares it, so a
//! hand-edited file with a newer version is refused rather than adopted.
//!
//! The feature's **approval state** lives alongside it at
//! `features/<name>/planning/approvals.json`, through the same versioned
//! store. `ApprovalState` deliberately carries no `version` field of its own —
//! the store stamps the schema version onto the JSON value, and the type
//! accepts it as an unknown field.
//!
//! The feature's **Run Receipt** lives at `features/<name>/execution/run.json`,
//! with its archive alongside it. That whole surface is [`run`]'s, including
//! the private legacy-board import that turns a pre-receipt
//! `execution/board.json` into a terminal imported receipt.
//!
pub mod linear;
pub mod remote;
pub mod run;
pub mod workflow_override;

use crate::domain::feature::{ApprovalState, Feature};
use crate::domain::name::FeatureName;
use crate::error::{Failure, FixAction};
use crate::store::layout::Layout;
use crate::store::versioned::{Migration, Policy, Store};

/// `feature.json`'s schema version. Matches [`Feature`]'s own constant —
/// the type owns the number, this module just wires it into the store.
pub(crate) const CURRENT_VERSION: u32 = 3;

/// `approvals.json`'s schema version. v2 removed the retired fourth gate;
/// see [`approvals_v1_to_v2`].
const APPROVALS_VERSION: u32 = 2;

/// The filename every feature's promotion record lives in, under its
/// feature directory. One file, not one-per-repo: promotions are a small
/// map and rewriting one file is atomic through the canonical writer.
const FEATURE_FILE: &str = "feature.json";

/// The advisory lock every [`Feature::update`] of one feature serialises on.
const LOCK_FILE: &str = "feature.json.lock";

/// The filename each feature's approval state lives in, under its planning
/// directory.
const APPROVALS_FILE: &str = "approvals.json";

/// The serde name of the gate that v2 retired. A string rather than a `Gate`
/// variant because the whole point is that the variant is gone.
const RETIRED_GATE: &str = "execution_graph";

/// The hard `feature.not_found` refusal every feature lookup shares.
pub(crate) fn feature_not_found(name: &FeatureName) -> Failure {
    Failure::blocked(
        "feature.not_found",
        format!("feature `{name}` does not exist"),
    )
    .expected("an existing feature")
    .actual(format!("`{name}` has no feature.json"))
    .fix(FixAction::safe(
        "feature.create_first",
        format!("Create it first with `ivar feature create {name}`."),
    ))
}

impl Feature {
    /// Read `features/<name>/feature.json`. `Ok(None)` when the feature has
    /// never been written — a feature created but never promoted.
    ///
    /// A file newer than this binary understands is a hard error; see
    /// [`Store::read`].
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the file exists but cannot be read, or
    /// is newer than this binary understands.
    pub fn read(layout: &Layout, name: &FeatureName) -> Result<Option<Self>, Failure> {
        store(layout, name).read().map_err(Failure::from)
    }

    /// Read a `feature.json` at `path`, outside any feature directory (a
    /// pulled snapshot's staging copy), through the same versioned store:
    /// an older file is migrated in place, a newer one refused.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the file cannot be read, or is newer than this
    /// binary understands.
    pub fn read_at(path: &camino::Utf8Path) -> Result<Option<Self>, Failure> {
        store_at(path.to_owned()).read().map_err(Failure::from)
    }

    /// Read the promotion record without persisting any migration.
    pub(crate) fn read_only(layout: &Layout, name: &FeatureName) -> Result<Option<Self>, Failure> {
        store(layout, name).read_only().map_err(Failure::from)
    }

    /// Read `features/<name>/feature.json`, or a hard `feature.not_found` —
    /// the refusal shared by every action that needs the feature to exist.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the feature does not exist, or its
    /// `feature.json` cannot be read.
    pub fn read_or_not_found(layout: &Layout, name: &FeatureName) -> Result<Self, Failure> {
        Self::read(layout, name)?.ok_or_else(|| feature_not_found(name))
    }

    /// Write this feature to `features/<name>/feature.json`, atomically, in
    /// canonical form. Creates the feature directory if it does not exist —
    /// `feature create` calls this on a brand-new feature.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the feature directory cannot be created
    /// or the file cannot be written.
    pub fn write(&self, layout: &Layout) -> Result<(), Failure> {
        let dir = layout.feature_dir(&self.name);
        crate::infra::fs::ensure_dir(&dir)?;
        store(layout, &self.name).write(self).map_err(Failure::from)
    }

    /// Take the lock every [`Feature::update`] of `name` serialises on,
    /// held until the returned value drops. For a writer that replaces
    /// `feature.json` without `update`, such as `feature pull`.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the lock file cannot be created or locked.
    pub(crate) fn lock(
        layout: &Layout,
        name: &FeatureName,
    ) -> Result<crate::infra::fs::Lock, Failure> {
        let dir = layout.feature_dir(name);
        crate::infra::fs::ensure_dir(&dir)?;
        Ok(crate::infra::fs::lock_exclusive(&dir.join(LOCK_FILE))?)
    }

    /// Read `features/<name>/feature.json`, apply `f`, and write the result,
    /// holding an exclusive lock on `feature.json.lock` throughout — the one
    /// way to change an existing feature record. Two writers that each read,
    /// modify and write would otherwise drop whichever update lands first.
    ///
    /// Nothing is written when `f` fails. Keep `f` short: every other writer
    /// of this feature waits on it.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the lock cannot be taken, the feature does not
    /// exist, `f` fails, or the record cannot be written.
    pub fn update<R>(
        layout: &Layout,
        name: &FeatureName,
        f: impl FnOnce(&mut Feature) -> Result<R, Failure>,
    ) -> Result<R, Failure> {
        let dir = layout.feature_dir(name);
        if !crate::infra::fs::is_dir(&dir)? {
            return Err(feature_not_found(name));
        }
        let _lock = Self::lock(layout, name)?;
        let mut feature = Self::read_or_not_found(layout, name)?;
        let out = f(&mut feature)?;
        feature.write(layout)?;
        Ok(out)
    }
}

impl ApprovalState {
    /// Read `features/<name>/planning/approvals.json`. `Ok(None)` when no
    /// gate has ever been approved or invalidated.
    ///
    /// A file newer than this binary understands is a hard error; see
    /// [`Store::read`].
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the file exists but cannot be read, or
    /// is newer than this binary understands.
    pub fn read(layout: &Layout, name: &FeatureName) -> Result<Option<Self>, Failure> {
        approvals_store(layout, name).read().map_err(Failure::from)
    }

    /// Write this approval state to
    /// `features/<name>/planning/approvals.json`, atomically, in canonical
    /// form. Creates the planning directory if it does not exist.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the planning directory cannot be
    /// created or the file cannot be written.
    pub fn write(&self, layout: &Layout, name: &FeatureName) -> Result<(), Failure> {
        crate::infra::fs::ensure_dir(&layout.planning_dir(name))?;
        approvals_store(layout, name)
            .write(self)
            .map_err(Failure::from)
    }
}

/// Migrate a feature.json from v0 → v1. Like `board.json`'s own `v0_to_v1`
/// step (now in [`run::legacy`]), `feature.json` has shipped with `version: 1`
/// stamped since it first existed — this step exists only to keep the chain contiguous from
/// 0, which [`Store::new`] requires once any migration is registered.
#[expect(
    clippy::unnecessary_wraps,
    reason = "signature is fixed by MigrateFn (store/versioned/mod.rs), shared across every migration step"
)]
fn feature_v0_to_v1(value: serde_json::Value) -> Result<serde_json::Value, String> {
    Ok(value)
}

/// Migrate a feature.json from v1 → v2. v2 adds `base: Option<BranchName>`
/// to `Feature` and `Promotion`, both `#[serde(default)]` — a v1 file has no
/// `base` field and deserialises it as `None` without this step's help. The
/// step is a version stamp only, filling nothing: `store` cannot import
/// `action`, and the feature's effective base (the declared branch, or the
/// repo's `default_branch`) is computed from the manifest, which this
/// module has no access to.
#[expect(
    clippy::unnecessary_wraps,
    reason = "signature is fixed by MigrateFn (store/versioned/mod.rs), shared across every migration step"
)]
fn feature_v1_to_v2(value: serde_json::Value) -> Result<serde_json::Value, String> {
    Ok(value)
}

/// Migrate a feature.json from v2 → v3. v3 adds the nested-integration
/// fields: `parent: Option<FeatureName>` and `integration: IntegrationOverride`
/// on `Feature`, and `integration_receipt: Option<IntegrationReceipt>` under
/// each promotion. All three are `#[serde(default)]`, so a v2 file would
/// deserialise without this step's help; the step still fills the explicit
/// empty shapes so the persisted v3 is the canonical form (and so a later
/// tool reading the file sees the fields it expects, not their absence).
fn feature_v2_to_v3(mut value: serde_json::Value) -> Result<serde_json::Value, String> {
    let root = value.as_object_mut().ok_or("feature must be an object")?;
    root.entry("parent").or_insert(serde_json::Value::Null);
    root.entry("integration").or_insert(serde_json::json!({}));
    let promotions = root
        .get_mut("promotions")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("feature is missing promotions")?;
    for promotion in promotions.values_mut() {
        promotion
            .as_object_mut()
            .ok_or("promotion must be an object")?
            .entry("integration_receipt")
            .or_insert(serde_json::Value::Null);
    }
    Ok(value)
}

/// The versioned store over one feature's file.
fn store(layout: &Layout, name: &FeatureName) -> Store<Feature> {
    store_at(layout.feature_dir(name).join(FEATURE_FILE))
}

fn store_at(path: camino::Utf8PathBuf) -> Store<Feature> {
    Store::new(
        path,
        vec![
            Migration::new(0, 1, feature_v0_to_v1),
            Migration::new(1, 2, feature_v1_to_v2),
            Migration::new(2, 3, feature_v2_to_v3),
        ],
        CURRENT_VERSION,
        Policy::Local,
    )
}

/// Migrate an approvals.json from v1 → v2.
///
/// v2 is the three-gate lifecycle. A v1 file carries a fourth record for the
/// `execution_graph` gate, and that gate no longer exists as a `Gate`
/// variant — so the record has to go *here*, at the JSON-value layer, before
/// `ApprovalState`'s derived `Deserialize` ever sees it. Left in place it
/// would not read as an unknown gate to be normalized away; it would fail the
/// whole file to parse, and a user's approvals would be unreadable rather
/// than merely one gate shorter.
///
/// Everything else is untouched: the first three records keep their order,
/// their states, and their fingerprints. What ivar knew a human had approved
/// does not change because a fourth gate stopped existing.
fn approvals_v1_to_v2(mut value: serde_json::Value) -> Result<serde_json::Value, String> {
    let root = value
        .as_object_mut()
        .ok_or("approval state must be an object")?;
    let gates = root
        .get_mut("gates")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("approval state is missing gates")?;
    gates.retain(|record| {
        record.get("gate").and_then(serde_json::Value::as_str) != Some(RETIRED_GATE)
    });
    Ok(value)
}

/// The versioned store over one feature's approvals file.
///
/// The chain starts at v1, not v0: `approvals.json` has been written with
/// `version: 1` stamped since it first existed, so there is no unversioned
/// predecessor to migrate from and a v0 file is refused as unreachable rather
/// than adopted.
fn approvals_store(layout: &Layout, name: &FeatureName) -> Store<ApprovalState> {
    Store::new(
        layout.planning_dir(name).join(APPROVALS_FILE),
        vec![Migration::new(1, 2, approvals_v1_to_v2)],
        APPROVALS_VERSION,
        Policy::Local,
    )
}

#[cfg(test)]
#[path = "../../tests/unit/store/feature.rs"]
mod tests;
