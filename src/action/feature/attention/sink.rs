//! The findings an attention read collects, before they are aged and ranked.

use super::{AttentionItem, AttentionOwner, AttentionState};
use crate::domain::name::{FeatureName, RepoName};
use crate::domain::session::{epoch_secs_from_rfc3339, rfc3339_from_epoch_secs};

/// An item with the sort keys the output does not carry.
pub(super) struct Ranked {
    pub(super) depth: usize,
    pub(super) item: AttentionItem,
}

/// One finding before it is aged and ranked.
pub(super) struct Finding<'a> {
    code: &'static str,
    state: AttentionState,
    owner: AttentionOwner,
    next_action: String,
    feature: &'a FeatureName,
    repo: Option<&'a RepoName>,
    observed_at: Option<&'a str>,
}

impl<'a> Finding<'a> {
    pub(super) fn new(
        (code, state, owner, next_action): (&'static str, AttentionState, AttentionOwner, String),
        feature: &'a FeatureName,
    ) -> Self {
        Self {
            code,
            state,
            owner,
            next_action,
            feature,
            repo: None,
            observed_at: None,
        }
    }

    pub(super) fn repo(mut self, repo: &'a RepoName) -> Self {
        self.repo = Some(repo);
        self
    }

    pub(super) fn observed(mut self, at: Option<&'a str>) -> Self {
        self.observed_at = at;
        self
    }
}

pub(super) struct Sink {
    pub(super) now: i64,
    pub(super) items: Vec<Ranked>,
}

impl Sink {
    pub(super) fn push(&mut self, depth: usize, finding: Finding<'_>) {
        let age_seconds = finding
            .observed_at
            .and_then(epoch_secs_from_rfc3339)
            .map(|at| u64::try_from((self.now - at).max(0)).unwrap_or(0));
        self.items.push(Ranked {
            depth,
            item: AttentionItem {
                code: finding.code.to_owned(),
                state: finding.state,
                owner: finding.owner,
                next_action: finding.next_action,
                feature: finding.feature.clone(),
                repo: finding.repo.cloned(),
                observed_at: finding.observed_at.map(str::to_owned),
                age_seconds,
            },
        });
    }

    /// The instant of this read, for evidence read live.
    #[allow(clippy::cast_precision_loss)] // epoch seconds are far below 2^53
    pub(super) fn observed_now(&self) -> String {
        rfc3339_from_epoch_secs(self.now as f64)
    }
}
