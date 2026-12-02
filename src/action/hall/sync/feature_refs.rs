//! After the hall push: the snapshot of every published feature whose
//! portable files changed since this machine last pushed or pulled it. A
//! feature never pushed stays local: its first publication is explicit.
//!
//! Only the snapshot ref goes, never a repo branch. Hall sync runs on its own
//! (cleanup, `agent run`, `skill sync`, the end of a discovery session), and
//! code reaches a remote only when the human sends it: `ivar feature push`,
//! a wave checkpoint, `execute pause`. "Changed" compares the portable tree
//! with the tree `remote.json` recorded, never with the snapshot's own tree:
//! a pull rewrites this machine's paths into the files, so a feature pulled
//! and left alone must not be pushed back.

use crate::action::feature::remote::push::{SyncScope, sync_feature};
use crate::action::feature::remote::recode;
use crate::domain::feature::Feature;
use crate::domain::name::FeatureName;
use crate::error::{Failure, Warning};
use crate::git::Git;
use crate::git::exec::FeatureRefs;
use crate::infra::fs;
use crate::store::feature::remote::RemoteRecord;
use crate::store::layout::{Layout, PORTABLE_PATHS};

use super::Run;

impl<G: Git> Run<'_, G> {
    /// Push the snapshot of every changed feature, in name order. Each
    /// refusal or failure is one warning, and none stops the next feature.
    pub(super) fn push_feature_snapshots(&mut self) {
        let features = match changed_features(self.layout, self.git) {
            Ok(features) => features,
            Err(failure) => {
                self.out.warnings.push(Warning::new(
                    "hall.feature_push_failed",
                    self.subject.clone(),
                    format!("no feature snapshot pushed: {}", failure.what),
                ));
                return;
            }
        };
        for feature in features {
            let warnings = sync_feature(self.layout, self.git, &feature, SyncScope::SnapshotOnly);
            self.out.warnings.extend(recode(
                warnings,
                "hall.feature_push_refused",
                "hall.feature_push_failed",
            ));
        }
    }
}

/// Every published feature of the hall, in name order, whose portable tree
/// differs from the one `remote.json` recorded. A feature this machine never
/// pushed or pulled is skipped: hall sync never publishes a feature for the
/// first time, `feature push` and the execution checkpoints do. A record or
/// tree that cannot be read counts as changed, so that `sync_feature` says
/// why. A hall without `.ivar/features/` has none.
///
/// # Errors
///
/// Returns [`Failure`] when `.ivar/features/` exists but cannot be listed.
fn changed_features(layout: &Layout, git: &impl Git) -> Result<Vec<FeatureName>, Failure> {
    let dir = layout.features_dir();
    if !fs::exists(&dir)? {
        return Ok(Vec::new());
    }
    let mut changed: Vec<FeatureName> = fs::read_dir(&dir)?
        .iter()
        // A rename leaves a symlink at the old name until it finishes.
        .filter(|entry| !matches!(fs::read_symlink(entry), Ok(fs::SymlinkTarget::Target(_))))
        .filter_map(|entry| FeatureName::new(entry.file_name()?.to_owned()).ok())
        .filter(|name| {
            matches!(Feature::read(layout, name), Ok(Some(feature)) if feature.name == *name)
        })
        .filter(|name| tree_changed(layout, git, name))
        .collect();
    changed.sort();
    Ok(changed)
}

fn tree_changed(layout: &Layout, git: &impl Git, name: &FeatureName) -> bool {
    let Ok(record) = RemoteRecord::read(layout, name) else {
        return true;
    };
    if record.snapshot.is_none() {
        return false;
    }
    let source = layout.feature_dir(name);
    let tree = git.portable_tree(layout.root(), &source, PORTABLE_PATHS);
    !tree.is_ok_and(|tree| record.tree.as_deref() == Some(tree.as_str()))
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/hall/sync_feature_refs.rs"]
mod tests;
