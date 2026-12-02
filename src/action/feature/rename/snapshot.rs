//! The snapshot ref's half of a rename: `refs/ivar/features/<old>` moves to
//! `refs/ivar/features/<new>` inside the remote step, and moves back when
//! the rename rolls back. Both directions can run again after an
//! interruption.

use serde::{Deserialize, Serialize};

use super::RenameOutcome;
use super::plan::{Blocker, RenamePlan};
use crate::action::feature::remote::lifecycle::remote_snapshot_tip;
use crate::action::feature::remote::push::{SyncScope, sync_feature};
use crate::action::feature::remote::{hall_remote, snapshot_ref};
use crate::domain::feature::Feature;
use crate::domain::name::FeatureName;
use crate::error::{Failure, Report};
use crate::git::Git;
use crate::git::exec::FeatureRefs;
use crate::store::feature::remote::RemoteRecord;
use crate::store::layout::Layout;

/// The snapshot a rename moves: the hall remote, and the tip read when the
/// rename was planned.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct SnapshotMove {
    pub(super) remote: String,
    pub(super) tip: String,
}

/// The move, and the blocker when the remote already holds the new name's
/// ref. Nothing when the name does not change or this machine never pushed
/// or pulled the feature.
///
/// # Errors
///
/// `feature.remote_absent` when the hall has no upstream, or the git error
/// when `ls-remote` fails.
pub(super) fn plan_move(
    layout: &Layout,
    git: &(impl Git + FeatureRefs),
    source: &Feature,
    new_name: &FeatureName,
) -> Result<(Option<SnapshotMove>, Option<Blocker>), Failure> {
    if *new_name == source.name || RemoteRecord::read(layout, &source.name)?.snapshot.is_none() {
        return Ok((None, None));
    }
    let remote = hall_remote(layout, git)?;
    let hall = layout.root();
    let target = snapshot_ref(new_name);
    let blocker = remote_snapshot_tip(git, hall, &remote, &target)?.map(|_| Blocker {
        scope: "snapshot".to_owned(),
        subject: new_name.to_string(),
        explanation: format!("The hall remote already holds `{target}`."),
    });
    let tip = remote_snapshot_tip(git, hall, &remote, &snapshot_ref(&source.name))?;
    Ok((tip.map(|tip| SnapshotMove { remote, tip }), blocker))
}

/// Forward: the snapshot under the new name, then the old name gone.
///
/// # Errors
///
/// The git error when the remote refuses: the new name taken by another
/// sha, or the old one moved since the rename was planned.
pub(super) fn move_ref(
    layout: &Layout,
    git: &impl FeatureRefs,
    plan: &RenamePlan,
) -> Result<(), Failure> {
    let Some(SnapshotMove { remote, tip }) = &plan.snapshot else {
        return Ok(());
    };
    let hall = layout.root();
    let old = snapshot_ref(&plan.old_feature.name);
    git.push_ref_with_lease(hall, remote, tip, &snapshot_ref(&plan.new_name), None)?;
    if remote_snapshot_tip(git, hall, remote, &old)?.is_some() {
        git.delete_remote_ref(hall, remote, &old, tip)?;
    }
    Ok(())
}

/// Rollback: the old name back, then the new name gone, but only while it
/// still names this rename's tip, so a ref another machine pushed stays.
///
/// # Errors
///
/// The git error when the remote cannot be reached or refuses.
pub(super) fn restore_ref(
    layout: &Layout,
    git: &impl FeatureRefs,
    plan: &RenamePlan,
) -> Result<(), Failure> {
    let Some(SnapshotMove { remote, tip }) = &plan.snapshot else {
        return Ok(());
    };
    let hall = layout.root();
    let old = snapshot_ref(&plan.old_feature.name);
    let new = snapshot_ref(&plan.new_name);
    if remote_snapshot_tip(git, hall, remote, &old)?.is_none() {
        git.push_ref_with_lease(hall, remote, tip, &old, None)?;
    }
    if remote_snapshot_tip(git, hall, remote, &new)?.as_deref() == Some(tip.as_str()) {
        git.delete_remote_ref(hall, remote, &new, tip)?;
    }
    Ok(())
}

/// After a rename that `moved` the ref: push the renamed files over it, so
/// the ref stops carrying the old `feature.json`. Best-effort, because the
/// rename is already done: a refusal or failure is a warning on its report.
pub(super) fn publish_renamed(
    layout: &Layout,
    mut report: Report<RenameOutcome>,
    moved: bool,
) -> Report<RenameOutcome> {
    if moved {
        let name = report.value.new_name.clone();
        report.warnings.extend(sync_feature(
            layout,
            &crate::git::System,
            &name,
            SyncScope::SnapshotOnly,
        ));
    }
    report
}
