//! The attention item for the feature tree's memory review.

use super::sink::{Finding, Sink};
use super::{AttentionOwner, AttentionState};
use crate::action::memory::review::{feature_heads, review_read_only_in};
use crate::action::memory::status::SpoolStatus;
use crate::domain::feature::Feature;
use crate::domain::name::FeatureName;
use crate::store::layout::Layout;

/// Memory, read without draining: only consolidated records count.
pub(super) fn memory_items(
    layout: &Layout,
    root: &FeatureName,
    feature: &Feature,
    sink: &mut Sink,
) {
    let review_cmd = format!("ivar memory review {root} --confirm");
    let unreviewed = |review_cmd: String| {
        (
            "attention.memory_unreviewed",
            AttentionState::Review,
            AttentionOwner::Coordinator,
            review_cmd,
        )
    };
    if SpoolStatus::read(&layout.memory_spool_dir()).files > 0 {
        sink.push(
            0,
            Finding::new(
                (
                    "attention.memory_pending",
                    AttentionState::Unknown,
                    AttentionOwner::Unknown,
                    "drain the capture spool, then read again: ivar memory status".to_owned(),
                ),
                root,
            ),
        );
        return;
    }
    if !layout.memory_db().exists() {
        sink.push(0, Finding::new(unreviewed(review_cmd), root));
        return;
    }
    match review_read_only_in(layout, root) {
        Err(_) => sink.push(
            0,
            Finding::new(
                (
                    "attention.memory_unreadable",
                    AttentionState::Unknown,
                    AttentionOwner::Unknown,
                    "repair memory: ivar doctor".to_owned(),
                ),
                root,
            ),
        ),
        Ok(report) => match &report.value.last {
            None => sink.push(0, Finding::new(unreviewed(review_cmd), root)),
            Some(last) => {
                let current = feature_heads(layout, feature);
                let moved = current
                    .iter()
                    .any(|(repo, head)| last.heads.get(repo).is_some_and(|then| then != head));
                if moved {
                    sink.push(
                        0,
                        Finding::new(
                            (
                                "attention.memory_outdated",
                                AttentionState::Review,
                                AttentionOwner::Coordinator,
                                review_cmd,
                            ),
                            root,
                        )
                        .observed(Some(&last.occurred_at)),
                    );
                }
            }
        },
    }
}
