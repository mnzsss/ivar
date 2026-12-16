//! Which `ivar` sessions belong to one Feature instance: only by session id,
//! never by a name that happens to appear in an observation.

use std::collections::{BTreeMap, BTreeSet};

use crate::domain::feature::RunReceipt;
use crate::domain::name::{FeatureName, SessionId};
use crate::domain::session::SessionState;
use crate::error::Failure;
use crate::store::layout::Layout;

/// Where a session's link to the feature was recorded.
pub(super) const COORDINATOR: &str = "coordinator";
pub(super) const CHECKPOINT: &str = "checkpoint";
pub(super) const SESSION: &str = "session";

/// The feature's sessions and why each one belongs to it.
pub(super) fn linked(
    layout: &Layout,
    feature: &FeatureName,
) -> Result<BTreeMap<String, BTreeSet<&'static str>>, Failure> {
    let mut found: BTreeMap<String, BTreeSet<&'static str>> = BTreeMap::new();
    let mut add = |id: &SessionId, via: &'static str| {
        found.entry(id.as_str().to_owned()).or_default().insert(via);
    };
    for receipt in runs(layout, feature)? {
        for coordinator in &receipt.coordinators {
            add(&coordinator.session, COORDINATOR);
        }
        for session in receipt
            .checkpoints
            .iter()
            .filter_map(|checkpoint| checkpoint.session.as_ref())
        {
            add(session, CHECKPOINT);
        }
    }
    let dir = layout.feature_sessions_dir(feature);
    for name in crate::action::feature::relations::feature_session_entries(layout, feature)? {
        let Ok(id) = SessionId::new(&name) else {
            continue;
        };
        // A directory is not enough: its own record must say it is bound here.
        let state = SessionState::read(&dir.join(&name))?;
        if state.is_some_and(|state| state.feature.as_ref() == Some(feature)) {
            add(&id, SESSION);
        }
    }
    Ok(found)
}

/// The current run and the archived ones, each run once: when the archive
/// still holds a copy of the current run, the current copy wins.
pub(super) fn runs(layout: &Layout, feature: &FeatureName) -> Result<Vec<RunReceipt>, Failure> {
    let current = RunReceipt::read(layout, feature)?;
    let mut seen = BTreeSet::new();
    let mut receipts = Vec::new();
    for receipt in current
        .into_iter()
        .chain(crate::store::feature::run::history(layout, feature)?)
    {
        if seen.insert(receipt.id.clone()) {
            receipts.push(receipt);
        }
    }
    Ok(receipts)
}
