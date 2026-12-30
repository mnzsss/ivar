//! What refuses an apply, each with its own code. The preview lists the same
//! facts as blockers.

use super::preview::{
    self, Waivers, blocked, blockers, no_plan_with_artifacts, plan_not_approved, preview_required,
};
use crate::domain::feature::{DeliveryPreview, FeatureIntegrationState, Gate, GateState};
use crate::domain::name::FeatureName;
use crate::error::{Failure, FixAction};
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

pub(super) fn refuse_descendants(
    feature_name: &FeatureName,
    preview: &DeliveryPreview,
) -> Result<(), Failure> {
    if preview.tree_blockers.is_empty() {
        return Ok(());
    }
    let names = preview
        .tree_blockers
        .iter()
        .map(|blocker| format!("{} ({})", blocker.feature, blocker.state))
        .collect::<Vec<_>>()
        .join(", ");
    Err(Failure::blocked(
        "deliver.descendants_block",
        format!(
            "cannot deliver `{feature_name}`: {} descendant(s) still block",
            preview.tree_blockers.len()
        ),
    )
    .expected("every descendant to be integrated, verified, or abandoned")
    .actual(names)
    .fix(FixAction::safe(
        "deliver.integrate_leaves_first",
        "Integrate the blocking descendants first, leaves first.",
    )))
}

/// The plan gate at apply. `Ok(true)` means `--no-plan` waived it; the caller
/// records that once every other blocker is cleared.
pub(super) fn check_plan_gate(
    layout: &Layout,
    feature_name: &FeatureName,
    preview: &DeliveryPreview,
    waivers: Waivers,
) -> Result<bool, Failure> {
    if waivers.no_plan && waivers.plan_artifacts {
        return Err(no_plan_with_artifacts(feature_name, preview.plan_gate));
    }
    if waivers.waives_plan(preview.plan_gate) {
        return Ok(true);
    }
    if preview.plan_gate != GateState::Approved {
        let plan_written =
            crate::action::plan::artifact_path(layout, feature_name, Gate::Plan).exists();
        return Err(plan_not_approved(
            feature_name,
            preview.plan_gate,
            plan_written,
            waivers.plan_artifacts,
        ));
    }
    Ok(false)
}

pub(super) fn check_fingerprint(
    feature_name: &FeatureName,
    presented: Option<String>,
    current: &str,
) -> Result<(), Failure> {
    // An empty or blank fingerprint is a placeholder, the same as no flag.
    let expected = presented
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| preview_required(feature_name))?;
    if expected != current {
        let options_differ = matches!(
            (preview::options_part(&expected), preview::options_part(current)),
            (Some(a), Some(b)) if a != b
        );
        if options_differ {
            return Err(Failure::blocked(
                "deliver.fingerprint_options_mismatch",
                format!(
                    "the apply options (`--name`, `--body`, `--draft`, `--repo`, `--only`, `--land`) differ from the preview's for feature `{feature_name}`; re-run the preview with the same options (the feature state may also have changed since)"
                ),
            )
            // Not echoing the presented value: its state half can equal the
            // current one, and neither refusal prints `current` or a part of it.
            .expected("the options the preview was taken with")
            .actual("the apply options hash differently from the preview's")
            .fix(FixAction::safe(
                "deliver.re_preview",
                format!(
                    "Run `ivar feature deliver {feature_name} --preview` again with the same flags you will apply with, then apply with the new fingerprint."
                ),
            )));
        }
        if preview::options_part(&expected).is_none() {
            return Err(Failure::blocked(
                "deliver.fingerprint_malformed",
                format!(
                    "the presented fingerprint for feature `{feature_name}` is not in the current `<state>.<options>` format (old-format or mistyped value)"
                ),
            )
            .expected("a fingerprint printed by the current `--preview`")
            .actual("a fingerprint in an unrecognised format")
            .fix(FixAction::safe(
                "deliver.re_preview",
                format!(
                    "Run `ivar feature deliver {feature_name} --preview` again, then apply with the new fingerprint exactly as printed."
                ),
            )));
        }
        return Err(Failure::blocked(
            "deliver.fingerprint_mismatch",
            format!("this fingerprint does not match the current state of feature `{feature_name}`; the state may have drifted since the preview"),
        )
        .expected(format!("the preview fingerprint `{expected}`"))
        // Printing `current` would let an apply with a placeholder fingerprint
        // read a valid one back, skipping the preview the human must review.
        .actual("the presented fingerprint differs from the current one")
        .fix(FixAction::safe(
            "deliver.re_preview",
            format!(
                "Run `ivar feature deliver {feature_name} --preview`, show it to the human, and apply with the fingerprint they approved."
            ),
        )));
    }
    Ok(())
}

/// A repo whose branch already shipped in a merged PR refuses with its own
/// code, before the generic blocker list: the preview lists the same fact as a
/// blocker, and this is the refusal an agent can match on.
pub(super) fn refuse_already_merged(
    feature_name: &FeatureName,
    manifest: &Manifest,
    preview: &DeliveryPreview,
) -> Result<(), Failure> {
    for repo in &preview.repos {
        let Some(merged) = &repo.merged_pr else {
            continue;
        };
        let default_branch = manifest
            .repos()
            .iter()
            .find(|declared| declared.name() == &repo.repo)
            .map_or(&repo.base_branch, |declared| declared.default_branch());
        return Err(merged.failure(feature_name, &repo.repo, &repo.local_branch, default_branch));
    }
    Ok(())
}

/// The catch-all after the specific refusals above: whatever the preview
/// still lists refuses here, so no listed blocker is ever informational.
pub(super) fn refuse_blockers(
    feature: &FeatureName,
    preview: &DeliveryPreview,
    waivers: Waivers,
) -> Result<(), Failure> {
    let remaining = blockers(preview, waivers);
    if remaining.is_empty() {
        Ok(())
    } else {
        Err(blocked(feature, &remaining))
    }
}

/// One sentence for why a descendant's state blocks delivery.
pub(super) fn blocker_reason(state: FeatureIntegrationState) -> String {
    match state {
        FeatureIntegrationState::Active => "work is still in progress".to_owned(),
        FeatureIntegrationState::Failed => "carries failed integration evidence".to_owned(),
        FeatureIntegrationState::Stale => "its receipt no longer matches live state".to_owned(),
        // Unreachable: blocking descendants are only ever these three.
        other => format!("its state is `{other}`"),
    }
}
