//! The snapshot ref's part in a feature's lifecycle: `feature cleanup` and
//! `feature delete` remove it, `feature rename` moves it
//! (`action::feature::rename::snapshot`).
//!
//! Cleanup and delete ask the hall remote whenever the hall has an
//! upstream, whatever `remote.json` says: another machine may have pushed a
//! feature this one never pushed or pulled. A hall without upstream makes no
//! network call, as offline as it always was.

use camino::Utf8Path;

use super::{hall_remote, snapshot_ref};
use crate::domain::name::FeatureName;
use crate::error::{Failure, Warning};
use crate::git::exec::FeatureRefs;
use crate::git::{self, Git};
use crate::store::feature::remote::RemoteRecord;
use crate::store::layout::Layout;

/// The sha `refname` names on `remote`, if any.
///
/// # Errors
///
/// Returns the git error when `ls-remote` fails.
pub(crate) fn remote_snapshot_tip(
    git: &impl FeatureRefs,
    hall: &Utf8Path,
    remote: &str,
    refname: &str,
) -> Result<Option<String>, git::Error> {
    Ok(git
        .list_remote_refs(hall, remote, refname)?
        .into_iter()
        .find(|(listed, _)| listed == refname)
        .map(|(_, sha)| sha))
}

/// Remove `feature`'s snapshot ref from the hall remote when it exists there,
/// leased on the tip `list_remote_refs` reports now. Never fails its caller:
/// a remote that cannot be reached or refuses is one
/// `feature.ref_delete_failed` warning; a hall without upstream is nothing.
/// When this machine never recorded a snapshot (`remote.json` names none),
/// the warning is advisory, so offline teardown of a feature never published
/// keeps today's exit code (R-NF-OFFLINE). Must run before the feature
/// directory (and its `remote.json`) is removed.
#[must_use]
pub(crate) fn delete_snapshot_ref(
    layout: &Layout,
    git: &(impl Git + FeatureRefs),
    feature: &FeatureName,
) -> Option<Warning> {
    let recorded = RemoteRecord::read(layout, feature)
        .map(|record| record.snapshot.is_some())
        .unwrap_or(true);
    let failure = delete(layout, git, feature).err()?;
    let refname = snapshot_ref(feature);
    let warning = Warning::new(
        "feature.ref_delete_failed",
        feature.as_str(),
        format!(
            "`{refname}` was not removed from the hall remote: {} ({}); \
             `git push <remote> --delete {refname}` removes it by hand",
            failure.what, failure.code
        ),
    );
    Some(if recorded {
        warning
    } else {
        warning.advisory()
    })
}

fn delete(
    layout: &Layout,
    git: &(impl Git + FeatureRefs),
    feature: &FeatureName,
) -> Result<(), Failure> {
    // No upstream: no remote to ask, and teardown stays offline.
    let remote = match hall_remote(layout, git) {
        Err(failure) if failure.code == "feature.remote_absent" => return Ok(()),
        other => other?,
    };
    let refname = snapshot_ref(feature);
    if let Some(tip) = remote_snapshot_tip(git, layout.root(), &remote, &refname)? {
        git.delete_remote_ref(layout.root(), &remote, &refname, &tip)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/feature/remote/lifecycle.rs"]
pub(crate) mod tests;
