//! Reading and writing `ivar.json`: `Manifest::read`, `Manifest::write`,
//! `Manifest::plan`, and `Manifest::migrate`, all through the versioned
//! [`Store`] with the committed-file policy.
//!
//! The data these move around lives in [`model`](super::model); the errors
//! they can return live in [`error`](super::error). `MigrationPlan` — what an
//! explicit migrate would do, without touching the file — lives here because
//! it is produced by [`Manifest::plan`] and consumed by `ivar migrate`.

use serde::Serialize;

use crate::store::layout::Layout;
use crate::store::versioned::{self, Inspection, Migration, Policy, Store};

use super::error::Error;
use super::model::{CURRENT_VERSION, Manifest};

/// Migrate a manifest from v1 → v2.
///
/// v2 adds the hall integration defaults (`integration`, with the embedded
/// `local`/`squash` values) and each repo's ordered `checks` list (empty by
/// default). Both fields are `#[serde(default)]`, so a v1 file would
/// deserialise without this step's help; the step still fills the explicit
/// shapes so the persisted v2 is canonical, and so a teammate whose binary is
/// older refuses the migrated file loudly rather than silently reading past
/// the new keys.
fn v1_to_v2(mut value: serde_json::Value) -> Result<serde_json::Value, String> {
    let root = value.as_object_mut().ok_or("manifest must be an object")?;
    root.entry("integration").or_insert_with(|| {
        serde_json::json!({
            "strategy": "squash",
            "via": "local"
        })
    });
    let repos = root
        .get_mut("repos")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("manifest is missing repos")?;
    for repo in repos {
        repo.as_object_mut()
            .ok_or("repo must be an object")?
            .entry("checks")
            .or_insert_with(|| serde_json::json!([]));
    }
    Ok(value)
}

/// Migrate a manifest from v2 → v3.
///
/// v3 adds `McpServerDef.oauth` — an optional pre-provisioned OAuth client
/// registration (`client_id`, `client_secret_env`) for an MCP server whose
/// host rejects a harness's own dynamic client registration. The field is
/// optional and `#[serde(skip_serializing_if = "Option::is_none")]`, so a v2
/// manifest — which never has an `oauth` entry carrying it — already
/// deserialises against the v3 shape without help. This step touches no
/// data; it exists so the chain stays contiguous and [`Manifest::migrate`]
/// has a registered step to run, which is what advances the version number
/// stamped on disk and lets `ivar migrate` describe the step honestly rather
/// than reporting nothing to do on a v2 file.
#[expect(
    clippy::unnecessary_wraps,
    reason = "signature is fixed by MigrateFn (store/versioned/mod.rs), shared across every migration step"
)]
fn v2_to_v3(value: serde_json::Value) -> Result<serde_json::Value, String> {
    Ok(value)
}

/// Migrate a manifest from v3 → v4.
///
/// v4 adds `McpOauth.token_url` and `McpOauth.resource` — optional discovered
/// endpoint metadata for OAuth-enabled MCP servers. The fields are optional and
/// `#[serde(skip_serializing_if = "Option::is_none")]`, so a v3 manifest already
/// deserialises against the v4 shape without help. This step touches no data;
/// it exists so the chain stays contiguous and [`Manifest::migrate`] has a
/// registered step to run.
#[expect(
    clippy::unnecessary_wraps,
    reason = "signature is fixed by MigrateFn (store/versioned/mod.rs), shared across every migration step"
)]
fn v3_to_v4(value: serde_json::Value) -> Result<serde_json::Value, String> {
    Ok(value)
}

/// Migrate a manifest from v4 → v5.
///
/// v5 removes `skills` (`skills.targets.{claude,opencode}`). Nothing ever
/// read it: skill targets follow `providers.available`. `Manifest` denies
/// unknown fields, so the key is dropped here rather than tolerated.
fn v4_to_v5(mut value: serde_json::Value) -> Result<serde_json::Value, String> {
    value
        .as_object_mut()
        .ok_or("manifest must be an object")?
        .remove("skills");
    Ok(value)
}

/// Migrate a manifest from v5 → v6.
///
/// v6 adds `context.profiles`, `context.default_profile` and each MCP
/// server's `tools` filter. All three are optional and skipped when absent, so
/// a v5 manifest already reads as v6 with nothing declared — the implicit `all`
/// profile, which restricts nothing — and this step touches no data. That is
/// also what makes it reversible: [`Manifest::rollback`] can restore the v5
/// file byte for byte for as long as none of the three is used.
#[expect(
    clippy::unnecessary_wraps,
    reason = "signature is fixed by MigrateFn (store/versioned/mod.rs), shared across every migration step"
)]
fn v5_to_v6(value: serde_json::Value) -> Result<serde_json::Value, String> {
    Ok(value)
}

/// What a v6 manifest uses that v5 has no place for, as `ivar.json` paths.
fn v6_only_content(root: &serde_json::Value) -> Vec<String> {
    let mut found = Vec::new();
    if let Some(context) = root.get("context") {
        for key in ["profiles", "default_profile"] {
            if context.get(key).is_some() {
                found.push(format!("context.{key}"));
            }
        }
    }
    let servers = root.get("mcp").and_then(serde_json::Value::as_array);
    for server in servers.into_iter().flatten() {
        if server.get("tools").is_some() {
            let name = server
                .get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("?");
            found.push(format!("mcp[{name}].tools"));
        }
    }
    found
}

/// Migrate a manifest from v6 → v7.
///
/// v7 adds `skills.expose_at_root`, optional and skipped when absent, so a v6
/// manifest already reads as v7 with nothing exposed and this step touches no
/// data. `Manifest` denies unknown fields, which is why the key needs a new
/// version: a v6 binary refuses a file that uses it. [`Manifest::rollback`]
/// restores the v6 file byte for byte while `skills` is not used.
#[expect(
    clippy::unnecessary_wraps,
    reason = "signature is fixed by MigrateFn (store/versioned/mod.rs), shared across every migration step"
)]
fn v6_to_v7(value: serde_json::Value) -> Result<serde_json::Value, String> {
    Ok(value)
}

/// Migrate a manifest from v7 → v8.
///
/// v8 adds `workflow`, optional and skipped when absent, so a v7 manifest
/// already reads as v8 with every stage inheriting and this step touches no
/// data. `Manifest` denies unknown fields, which is why the key needs a new
/// version: a v7 binary refuses a file that uses it. [`Manifest::rollback`]
/// restores the v7 file byte for byte while `workflow` is not used.
#[expect(
    clippy::unnecessary_wraps,
    reason = "signature is fixed by MigrateFn (store/versioned/mod.rs), shared across every migration step"
)]
fn v7_to_v8(value: serde_json::Value) -> Result<serde_json::Value, String> {
    Ok(value)
}

/// What a v8 manifest uses that v7 has no place for, as `ivar.json` paths.
fn v8_only_content(root: &serde_json::Value) -> Vec<String> {
    if root.get("workflow").is_some() {
        vec!["workflow".to_owned()]
    } else {
        Vec::new()
    }
}

/// What a v7 manifest uses that v6 has no place for, as `ivar.json` paths.
fn v7_only_content(root: &serde_json::Value) -> Vec<String> {
    if root.get("skills").is_some() {
        vec!["skills".to_owned()]
    } else {
        Vec::new()
    }
}

/// The rollbacks this build knows: from a version, the version before it and
/// what the file may not use for that step. A migration that ships without a
/// row here is not reversible, and [`Manifest::rollback`] refuses it.
type LostFn = fn(&serde_json::Value) -> Vec<String>;
const ROLLBACKS: [(u32, u32, LostFn); 3] = [
    (8, 7, v8_only_content),
    (7, 6, v7_only_content),
    (6, 5, v6_only_content),
];

/// What migrating `ivar.json` would do. Produced by [`Manifest::plan`], which
/// never touches the file.
///
/// Distinct from [`Inspection`] in one way that matters: `Inspection` reports
/// what the *version numbers* say, while this reports what would actually
/// happen — [`Self::Unreachable`] is the case where the file is older and there
/// is no chain to advance it, which `Inspection` calls `NeedsMigration` and
/// [`Manifest::migrate`] would refuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "plan", rename_all = "snake_case")]
pub enum MigrationPlan {
    /// Already current. Nothing to do.
    Current { version: u32 },
    /// Older, with a migration chain that reaches the current version.
    Available { from: u32, to: u32 },
    /// Older, and no migration reaches it. For `ivar.json` this means a file
    /// with no `version` field, which is not an `ivar.json` at all.
    Unreachable { from: u32, to: u32 },
    /// Newer than this build understands. Refused, and never modified.
    TooNew { found: u32, highest: u32 },
}

impl Manifest {
    /// Read `ivar.json` from `layout`'s hall root.
    ///
    /// `Ok(None)` if the file is absent. A present-but-unparseable file, an
    /// unknown key, a schema version newer than this binary understands, or a
    /// violated invariant are all hard errors — see the module doc comment.
    ///
    /// A missing (or non-numeric) `version` field is refused by
    /// [`versioned::Store`] itself, as [`versioned::Error::NoMigrationPath`]:
    /// `ivar.json`'s chain is empty (see "Why v1 and not v2" above), so there
    /// is no v0 to migrate from and a file detected at v0 is not an
    /// `ivar.json`. This module only renames that refusal into its own terms.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MissingVersion`] if the file has no `version`
    /// field, or another [`Error`] if it cannot be read or fails
    /// validation.
    pub fn read(layout: &Layout) -> Result<Option<Self>, Error> {
        let manifest = match Self::open(layout).read() {
            Ok(manifest) => manifest,
            // The store refuses data it has no migration path to. For
            // `ivar.json` — chain empty, first public version 1 — that means
            // exactly one thing, and this module can say it in the user's
            // terms rather than the store's.
            Err(versioned::Error::NoMigrationPath { path, .. }) => {
                return Err(Error::MissingVersion { path });
            }
            Err(other) => return Err(Error::Store(other)),
        };

        let Some(manifest) = manifest else {
            return Ok(None);
        };
        manifest.validate()?;
        Ok(Some(manifest))
    }

    /// Write `manifest` to `layout`'s hall root: canonical JSON, atomic, and
    /// subject to [`Policy::Committed`] (a `write` while the on-disk file is
    /// older than [`CURRENT_VERSION`] refuses, directing the caller at
    /// `ivar migrate` — see [`versioned`]).
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] if `manifest` fails validation or cannot be
    /// written.
    pub fn write(layout: &Layout, manifest: &Self) -> Result<(), Error> {
        manifest.validate()?;
        Self::open(layout).write(manifest).map_err(Error::Store)
    }

    /// What an explicit migrate would do to `ivar.json`, without touching it.
    ///
    /// `Ok(None)` if there is no `ivar.json` at all. Never fails on a file this
    /// binary cannot open — reporting safely on such a file is the point, and
    /// is what lets `ivar migrate` describe a too-new hall instead of refusing
    /// to speak about it.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] if the store's inspection fails for a
    /// reason other than the file being absent.
    pub fn plan(layout: &Layout) -> Result<Option<MigrationPlan>, Error> {
        let store = Self::open(layout);
        let Some(inspection) = store.inspect().map_err(Error::Store)? else {
            return Ok(None);
        };
        Ok(Some(match inspection {
            Inspection::Current => MigrationPlan::Current {
                version: CURRENT_VERSION,
            },
            Inspection::TooNew { detected, current } => MigrationPlan::TooNew {
                found: detected,
                highest: current,
            },
            Inspection::NeedsMigration { detected, current } => {
                // `NeedsMigration` says "older", not "reachable". Asking the
                // store settles which, so the preview cannot promise a
                // migration that the migrate itself would refuse.
                if store.has_migration_path(detected) {
                    MigrationPlan::Available {
                        from: detected,
                        to: current,
                    }
                } else {
                    MigrationPlan::Unreachable {
                        from: detected,
                        to: current,
                    }
                }
            }
        }))
    }

    /// Advance `ivar.json`'s on-disk schema version, writing the migrated form.
    ///
    /// This is the only way a committed file's version ever moves — see
    /// [`Policy::Committed`]. Callers are expected to have shown
    /// [`Self::plan`] and got a human's answer first; nothing here asks.
    ///
    /// Validation gates the write. A file whose content the current binary
    /// refuses — a retired MCP transport, say — is left exactly as it was
    /// rather than stamped to the new version with the offending content
    /// intact: that combination is unreadable afterwards, and the failed
    /// migration would be indistinguishable from a completed one.
    ///
    /// `Ok(None)` if there is no `ivar.json`.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] if the file cannot be read/migrated or
    /// written, or the migrated form fails validation.
    pub fn migrate(layout: &Layout) -> Result<Option<Self>, Error> {
        // `read` migrates in memory and validates; under `Policy::Committed`
        // it leaves the file untouched, so nothing is written until the
        // migrated form is known to be valid.
        let Some(manifest) = Self::read(layout)? else {
            return Ok(None);
        };
        Self::open(layout)
            .migrate()
            .map_err(Error::Store)?
            .ok_or_else(|| Error::MissingVersion {
                path: layout.manifest(),
            })?;
        Ok(Some(manifest))
    }

    /// Take `ivar.json` back from v8 to v7, the reverse of [`Self::migrate`]'s
    /// last step.
    ///
    /// Refuses while the file uses anything v7 cannot hold (`workflow`):
    /// dropping it would change which models a feature runs on, and a rollback
    /// must not. Remove it first, or stay on v8. `Ok(None)` if there is no
    /// `ivar.json`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::RollbackNotApplicable`] when the file is not at v8,
    /// [`Error::RollbackWouldLose`] naming what v7 cannot hold, or another
    /// [`Error`] if the file cannot be read or written.
    pub fn rollback(layout: &Layout) -> Result<Option<u32>, Error> {
        let Some(mut raw) = Self::check_rollback_raw(layout)? else {
            return Ok(None);
        };
        let path = layout.manifest();
        let previous = Self::rollback_target(CURRENT_VERSION);
        if let Some(root) = raw.as_object_mut() {
            root.insert("version".to_owned(), serde_json::json!(previous));
            root.insert(
                "$schema".to_owned(),
                serde_json::json!(super::model::manifest_schema_url(previous)),
            );
        }
        crate::infra::json::write_canonical(&path, &raw).map_err(versioned::Error::from)?;
        Ok(Some(previous))
    }

    fn rollback_target(from: u32) -> u32 {
        ROLLBACKS
            .iter()
            .find(|(f, ..)| *f == from)
            .map_or(from, |(_, to, _)| *to)
    }

    /// Refuse a rollback that cannot happen, without writing anything.
    ///
    /// # Errors
    ///
    /// The refusals of [`Self::rollback`].
    pub fn check_rollback(layout: &Layout) -> Result<(), Error> {
        Self::check_rollback_raw(layout).map(drop)
    }

    fn check_rollback_raw(layout: &Layout) -> Result<Option<serde_json::Value>, Error> {
        let path = layout.manifest();
        let Some(raw) =
            crate::infra::json::read::<serde_json::Value>(&path).map_err(versioned::Error::from)?
        else {
            return Ok(None);
        };
        let found = versioned::detect_version(&raw);
        let Some((_, _, only_in_found)) = ROLLBACKS.iter().find(|(from, ..)| *from == found) else {
            return Err(Error::RollbackNotApplicable { path, found });
        };
        if found != CURRENT_VERSION {
            return Err(Error::RollbackNotApplicable { path, found });
        }
        let lost = only_in_found(&raw);
        if !lost.is_empty() {
            return Err(Error::RollbackWouldLose { path, lost });
        }
        Ok(Some(raw))
    }

    /// The [`Store`] this module reads and writes `ivar.json` through. Built
    /// fresh on every call — cheap, and keeps this module stateless.
    ///
    /// The migration chain begins at v1, the format's first public version.
    /// Through the store's baseline semantics, a v1 file migrates in memory on
    /// read (and, on an explicit migrate, on disk); a v0 (unversioned) file
    /// has no migration path and is refused — mapped to [`Error::MissingVersion`]
    /// by [`Self::read`].
    fn open(layout: &Layout) -> Store<Self> {
        Store::new(
            layout.manifest(),
            vec![
                Migration::new(1, 2, v1_to_v2),
                Migration::new(2, 3, v2_to_v3),
                Migration::new(3, 4, v3_to_v4),
                Migration::new(4, 5, v4_to_v5),
                Migration::new(5, 6, v5_to_v6),
                Migration::new(6, 7, v6_to_v7),
                Migration::new(7, 8, v7_to_v8),
            ],
            CURRENT_VERSION,
            Policy::Committed,
        )
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/store/manifest/persistence.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/store/manifest/persistence_legacy.rs"]
mod legacy_tests;

#[cfg(test)]
#[path = "../../../tests/unit/store/manifest/persistence_versions.rs"]
mod version_tests;
