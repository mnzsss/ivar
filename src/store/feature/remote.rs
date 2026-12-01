//! `features/<name>/remote.json`: what this machine last saw on the hall
//! remote for one feature, which is the snapshot tip and each repo's branch
//! tip it last pushed or pulled.
//!
//! Local state through the versioned [`Store`] with [`Policy::Local`], like
//! the Run Receipt in [`super::run`]. It is the lease source for
//! `feature push` and the "unpushed local changes" test for `feature pull`,
//! so it never travels: it is not in
//! [`PORTABLE_PATHS`](crate::store::layout::PORTABLE_PATHS).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::domain::name::FeatureName;
use crate::error::Failure;
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::versioned::{Policy, Store};

/// `remote.json`'s schema version. v1 has no predecessor, so there is no
/// migration chain, and a file with no `version` is refused.
const VERSION: u32 = 1;

/// The tips this machine last pushed or pulled for one feature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteRecord {
    /// Schema version, stamped by the store.
    pub version: u32,
    /// The snapshot commit on `refs/ivar/features/<feature>`, or `None`
    /// before the first push or pull.
    pub snapshot: Option<String>,
    /// The tree id (`FeatureRefs::portable_tree`) of this machine's portable
    /// files right after that push or pull, after pull's path rewrite.
    /// "Changed here since" means the current tree differs from this one,
    /// never from the snapshot's tree: a pulled receipt names this machine's
    /// paths, which is not a local change.
    #[serde(default)]
    pub tree: Option<String>,
    /// Repo name → the feature branch's commit on its remote.
    #[serde(default)]
    pub branches: BTreeMap<String, String>,
}

impl Default for RemoteRecord {
    fn default() -> Self {
        Self {
            version: VERSION,
            snapshot: None,
            tree: None,
            branches: BTreeMap::new(),
        }
    }
}

impl RemoteRecord {
    /// Read the record. A feature this machine never pushed or pulled has no
    /// file, and reads as [`RemoteRecord::default`].
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the file exists but cannot be read, or is
    /// newer than this binary understands.
    pub fn read(layout: &Layout, feature: &FeatureName) -> Result<RemoteRecord, Failure> {
        Ok(store(layout, feature)
            .read()
            .map_err(Failure::from)?
            .unwrap_or_default())
    }

    /// Write the record atomically, creating the feature dir if needed.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the directory cannot be created or the file
    /// cannot be written.
    pub fn write(&self, layout: &Layout, feature: &FeatureName) -> Result<(), Failure> {
        fs::ensure_dir(&layout.feature_dir(feature))?;
        store(layout, feature).write(self).map_err(Failure::from)
    }
}

fn store(layout: &Layout, feature: &FeatureName) -> Store<RemoteRecord> {
    Store::new(
        layout.remote_record(feature),
        Vec::new(),
        VERSION,
        Policy::Local,
    )
}

#[cfg(test)]
#[path = "../../../tests/unit/store/feature/remote.rs"]
mod tests;
