//! `ivar feature list --remote`: the features whose snapshot is on the hall
//! remote, and the same listing for `ivar sync`'s report.
//!
//! One `ls-remote` of `refs/ivar/features/*`. A snapshot's push time is its
//! committer time, read from the hall's object store; a snapshot this hall
//! never pushed or pulled is not there, so that one ref is fetched into the
//! local-only `refs/ivar/remote/features/` first. Nothing is pulled. A
//! snapshot whose fetch or push time fails is left out of the listing with a
//! `feature.remote_snapshot_unreadable` warning naming it; the others still
//! list.

use std::io;

use serde::Serialize;

use super::hall_remote;
use crate::action::{Ctx, discover_hall};
use crate::domain::name::FeatureName;
use crate::domain::session::rfc3339_from_epoch_secs;
use crate::error::{Failure, Outcome, Report, Warning, WriteHuman};
use crate::git::{self, exec::FeatureRefs};
use crate::infra::fs;
use crate::store::feature::remote::RemoteRecord;
use crate::store::layout::Layout;

const PREFIX: &str = "refs/ivar/features/";

/// One feature whose snapshot ref is on the hall remote.
#[derive(Debug, Clone, Serialize)]
pub struct RemoteFeature {
    /// The feature.
    pub name: FeatureName,
    /// The snapshot commit the remote ref names.
    pub sha: String,
    /// That commit's committer time, in seconds since the epoch: when it
    /// was made, just before its push.
    pub pushed_at: i64,
    /// Whether the feature exists in this hall.
    pub local: bool,
    /// Whether it exists here and the remote holds a snapshot other than the
    /// one this machine last pushed or pulled.
    pub ahead_of_local: bool,
}

/// What `ivar feature list --remote` found.
#[derive(Debug, Clone, Serialize)]
pub struct RemoteListOutcome {
    /// The hall remote that was listed.
    pub remote: String,
    /// One entry per snapshot ref, in name order.
    pub features: Vec<RemoteFeature>,
}

impl WriteHuman for RemoteListOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        if self.features.is_empty() {
            return writeln!(w, "No features on the hall remote `{}`.", self.remote);
        }
        writeln!(w, "Features on the hall remote `{}`:", self.remote)?;
        let mut table = crate::infra::table::new(&["FEATURE", "PUSHED", "HERE"]);
        for feature in &self.features {
            let pushed = rfc3339_from_epoch_secs(feature.pushed_at as f64);
            let here = match (feature.local, feature.ahead_of_local) {
                (false, _) => "no: `ivar feature pull` brings it",
                (true, true) => "behind the remote",
                (true, false) => "yes",
            };
            let pushed = pushed.get(..19).unwrap_or(&pushed);
            table.add_row(vec![feature.name.as_str(), pushed, here]);
        }
        crate::infra::table::write(w, &table)
    }
}

/// `ivar feature list --remote`.
///
/// # Errors
///
/// Refuses with `feature.remote_absent` when the hall branch has no
/// upstream; fails when the hall remote cannot be listed.
pub fn list(ctx: &Ctx) -> Outcome<RemoteListOutcome> {
    let layout = discover_hall(ctx)?;
    let git = git::System;
    let remote = hall_remote(&layout, &git)?;
    let (features, warnings) = list_remote(&layout, &git)?;
    Ok(Report::with_warnings(
        RemoteListOutcome { remote, features },
        warnings,
    ))
}

/// Every feature snapshot on the hall remote, in name order, and one
/// `feature.remote_snapshot_unreadable` warning per snapshot left out
/// because its fetch or push time failed.
///
/// # Errors
///
/// Refuses with `feature.remote_absent` when the hall branch has no
/// upstream; fails when `ls-remote` or a read of this hall's records fails.
pub(crate) fn list_remote(
    layout: &Layout,
    git: &(impl git::Git + FeatureRefs),
) -> Result<(Vec<RemoteFeature>, Vec<Warning>), Failure> {
    let hall = layout.root();
    let remote = hall_remote(layout, git)?;
    let (mut features, mut warnings) = (Vec::new(), Vec::new());
    for (refname, sha) in git.list_remote_refs(hall, &remote, &format!("{PREFIX}*"))? {
        let Some(name) = refname
            .strip_prefix(PREFIX)
            .and_then(|name| FeatureName::new(name).ok())
        else {
            continue;
        };
        let pushed_at = match git.commit_time(hall, &sha) {
            Ok(time) => time,
            Err(_) => match git
                .fetch_ref(hall, &remote, &refname)
                .and_then(|_| git.commit_time(hall, &sha))
            {
                Ok(time) => time,
                Err(error) => {
                    warnings.push(Warning::new(
                        "feature.remote_snapshot_unreadable",
                        name.as_str(),
                        format!("snapshot {sha} left out of the listing: {error}"),
                    ));
                    continue;
                }
            },
        };
        let local = fs::is_dir(&layout.feature_dir(&name))?;
        let ahead_of_local =
            local && RemoteRecord::read(layout, &name)?.snapshot.as_deref() != Some(sha.as_str());
        features.push(RemoteFeature {
            name,
            sha,
            pushed_at,
            local,
            ahead_of_local,
        });
    }
    features.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((features, warnings))
}
