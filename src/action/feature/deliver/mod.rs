//! `ivar feature deliver` — preview, then push + PR, a feature's promoted repos.

pub mod input;
pub mod land;
pub mod metadata;
pub mod outcome;

pub(crate) mod attribution;
mod contracts;
mod events;
mod evidence;
mod memory_gate;
mod plan_skip;
mod preview;
mod push;
pub(crate) mod repos;
pub(crate) mod run_gate;

pub use input::{DeliverInput, PullRequestMetadata, RepoMetadataOverride};
pub use outcome::{
    ContractResult, DeliverOutcome, LandResult, PullRequestRef, PushResult, RepoCheckResult,
};

use crate::action::Ctx;
use crate::action::discover_hall;
use crate::action::feature::relations;
#[cfg(test)]
use crate::action::feature::relations::read_feature;
use crate::action::feature::verification;
use crate::action::memory::delivery::Emitter;
use crate::action::plan::identity::PlanIdentity;
use crate::action::read_manifest;
use crate::domain::delivery_event::DeliveryScope;
use crate::domain::feature::{
    DeliveryAction, DeliveryMode, DeliveryPreview, DeliveryTreeBlocker, Feature,
    FeatureIntegrationState, Gate, GateState, MemoryReviewGate, RunGate,
};
use crate::domain::name::FeatureName;
use crate::error::{Failure, FixAction, Outcome, Report, Warning};
use crate::git;
use crate::infra::git_url::hide_credentials;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

use preview::{
    Waivers, apply_command, blocked, blockers, fingerprint_for, no_plan_with_artifacts,
    plan_gate_state, plan_not_approved, preview_required,
};
use repos::{build_repos, order_by_dependencies};

fn preflight_and_resolve(
    ctx: &Ctx,
    layout: &Layout,
    manifest: &Manifest,
    git: &git::System,
    input: &DeliverInput,
) -> Result<(FeatureName, Feature, DeliveryPreview, Vec<Warning>), Failure> {
    let feature_name = FeatureName::new(input.feature.clone())?;
    let feature = relations::read_feature(layout, &feature_name)?;
    let selection = metadata::selected_repos(&feature, input)?;

    // Resolve delivery metadata after loading the feature so validation
    // can reject land mode, duplicate and unpromoted groups, and body files.
    let resolved_metadata = metadata::resolve(ctx, &feature, input)?;

    // Only a root delivers. A child's work belongs to its parent — the exact
    // fix names the verb that moves it there.
    if let Some(parent_name) = &feature.parent {
        return Err(Failure::blocked(
            "deliver.child_requires_integration",
            format!("feature `{feature_name}` is a child; it delivers into its parent, not to the remote"),
        )
        .expected("a root feature (one with no parent) to deliver")
        .actual(format!("`{feature_name}` is a subfeature of `{parent_name}`"))
        .fix(
            FixAction::safe(
                "deliver.integrate_child",
                format!("Integrate the child into its parent: `ivar feature integrate {feature_name}`."),
            )
            .command(format!("ivar feature integrate {feature_name}")),
        ));
    }

    // The tree is read as a whole: a corrupt lineage refuses loudly, and the
    // root's blocking descendants are derived from it.
    relations::read_all(layout)?;
    let blockers = relations::blocking_descendants(git, layout, manifest, &feature)?;
    let tree_blockers: Vec<DeliveryTreeBlocker> = blockers
        .iter()
        .map(|entry| DeliveryTreeBlocker {
            feature: entry.feature.clone(),
            depth: entry.depth,
            state: entry.state,
            reason: blocker_reason(entry.state),
        })
        .collect();

    let plan_gate = plan_gate_state(layout, &feature_name)?;
    let (memory_review, memory_warnings) =
        memory_gate::memory_gate(layout, &feature_name, &feature);

    let mode = if input.land {
        DeliveryMode::Land
    } else {
        DeliveryMode::Push
    };

    let mut repos = build_repos(
        git,
        layout,
        manifest,
        &feature,
        mode,
        &resolved_metadata,
        &selection,
    )?;
    repos.sort_by(|a, b| a.repo.cmp(&b.repo));
    order_by_dependencies(&mut repos);
    // An unreadable plan.md or tasks packet is a hard error on purpose: the
    // identity is fingerprinted, and a preview that silently skipped it could
    // be applied against a different plan. A missing plan.md is `None`.
    let plan_identity = PlanIdentity::read(&layout.plan_dir(&feature_name).join("plan.md"))?
        .map(|identity| identity.fingerprint);

    let contracts = contracts::for_preview(git, layout, manifest, &feature, &selection, &repos)?;

    let run = run_gate::evaluate_run(layout, &feature_name, plan_identity.as_deref(), &repos);

    let mut preview = DeliveryPreview {
        feature: feature_name.clone(),
        mode,
        plan_gate,
        plan_identity,
        repos,
        tree_blockers,
        memory_review,
        run,
        contracts,
        // Placeholder only: `fingerprint_for` hashes the preview with this
        // field blanked, so it is filled in on the next line, before the
        // preview is used anywhere.
        fingerprint: String::new(),
    };
    preview.fingerprint = preview::composite_fingerprint(&fingerprint_for(&preview)?, input);
    attribution::check(git, layout, &preview)?;

    let mut warnings = memory_warnings;
    for reason in &preview.run.reasons {
        match preview.run.gate {
            RunGate::Stale => warnings.push(
                Warning::new(
                    "deliver.run_not_current",
                    feature_name.to_string(),
                    reason.clone(),
                )
                .advisory(),
            ),
            RunGate::Failed if run_gate::draft_diagnostic(&preview.repos) => warnings.push(
                Warning::new(
                    "deliver.run_diagnostic_draft",
                    feature_name.to_string(),
                    format!("{reason}; delivering only as a new draft pull request"),
                )
                .advisory(),
            ),
            _ => {}
        }
    }
    warn_untitled(&preview, &feature_name, &mut warnings);

    Ok((feature_name, feature, preview, warnings))
}

fn warn_untitled(
    preview: &DeliveryPreview,
    feature_name: &FeatureName,
    warnings: &mut Vec<Warning>,
) {
    for repo in &preview.repos {
        if repo.action == DeliveryAction::NewPr && repo.pr_title.is_none() {
            warnings.push(Warning::new(
                "deliver.title_is_branch_name",
                repo.repo.to_string(),
                format!(
                    "no --name given, so the new pull request is titled `{feature_name}`; pass --name \"<type>: <subject>\""
                ),
            )
            .advisory());
        }
    }
}

fn run_land_checks(
    manifest: &Manifest,
    layout: &Layout,
    feature: &Feature,
    preview: &DeliveryPreview,
    emitter: &Emitter<'_>,
) -> Result<Vec<RepoCheckResult>, Failure> {
    let mut checks = Vec::new();
    for repo in &preview.repos {
        let worktree = layout.repo_worktree(&repo.repo, &feature.branch);
        let repo_checks = verification::checks_for(manifest, &repo.repo);
        let run = verification::run(&repo_checks, &worktree)?;
        let passed = run.results.iter().all(|result| result.success);
        let result_for_repo = RepoCheckResult {
            repo: repo.repo.clone(),
            passed,
            results: run.results,
        };
        events::emit_checks(
            emitter,
            DeliveryScope::for_repo(
                feature,
                repo.repo.as_str(),
                repo.source_sha.as_deref().unwrap_or_default(),
            ),
            &result_for_repo,
        );
        checks.push(result_for_repo);
        if !passed {
            return Err(Failure::blocked(
                "deliver.checks_failed",
                format!("verification checks failed for repo `{}`", repo.repo),
            )
            .expected("all verification checks to pass before landing")
            .actual(format!("verification checks failed in `{}`", repo.repo))
            .fix(FixAction::safe(
                "deliver.fix_checks",
                format!(
                    "Fix the failing verification checks in `{}` before landing.",
                    repo.repo
                ),
            )));
        }
    }
    Ok(checks)
}

pub fn deliver(ctx: &Ctx, input: DeliverInput) -> Outcome<DeliverOutcome> {
    let layout = discover_hall(ctx)?;
    let emitter = ctx.emitter(&layout);
    let applying = !input.preview;
    let feature = input.feature.clone();
    let presented = input.fingerprint.clone();
    let mut result = run(ctx, &layout, &emitter, input);
    match &mut result {
        // Git and the fingerprint needed the whole address. Nothing after this
        // does: apply builds its own preview and never reads this one back.
        Ok(report) => {
            for repo in &mut report.value.preview.repos {
                repo.remote = hide_credentials(&repo.remote);
            }
        }
        Err(failure) if applying => {
            events::emit_refused(&emitter, &layout, &feature, presented.as_deref(), failure);
        }
        Err(_) => {}
    }
    result
}

fn run(
    ctx: &Ctx,
    layout: &Layout,
    emitter: &Emitter<'_>,
    input: DeliverInput,
) -> Outcome<DeliverOutcome> {
    let manifest = read_manifest(layout)?;
    let git = git::System;
    let skipping = memory_gate::check_skip(&input)?;
    let no_plan = plan_skip::check(&input)?;
    let (feature_name, feature, preview, memory_warnings) =
        preflight_and_resolve(ctx, layout, &manifest, &git, &input)?;
    // Read live, so a plan written after the preview voids `--no-plan`.
    let plan_artifacts = plan_skip::any_artifact(layout, &feature_name);

    if input.preview {
        return Ok(preview_report(
            layout,
            &input,
            preview,
            plan_artifacts,
            memory_warnings,
        ));
    }

    refuse_descendants(&feature_name, &preview)?;
    let waivers = Waivers {
        skip_memory_review: skipping,
        no_plan,
        plan_artifacts,
    };
    let plan_waived = check_plan_gate(layout, &feature_name, &preview, waivers)?;

    if preview.memory_review == MemoryReviewGate::Missing && !skipping {
        return Err(memory_gate::memory_not_reviewed(&feature_name));
    }

    check_fingerprint(&feature_name, input.fingerprint, &preview.fingerprint)?;
    let skipped = input
        .skip_memory_review
        .filter(|_| preview.memory_review == MemoryReviewGate::Missing);

    if input.land {
        let plans = land::preflight(&git, layout, &feature, &preview)?;
        refuse_blockers(&feature_name, &preview, waivers)?;
        if plan_waived && let Some(reason) = &input.no_plan {
            events::emit_plan_skipped(emitter, &feature, reason);
        }
        let mut warnings = memory_warnings;
        evidence::revalidate(&git, layout, &manifest, &preview)?;
        contracts::refuse_vanished_declaration(layout)?;
        let checks = run_land_checks(&manifest, layout, &feature, &preview, emitter)?;
        let contract_results = run_approved_contracts(&git, layout, &manifest, &feature, &preview)?;
        let land_results = land::execute(&git, layout, &plans, &mut warnings)?;
        events::emit_land_outcome(emitter, &feature, &preview.repos, &land_results);
        if let Some(reason) = &skipped {
            memory_gate::record_skip(layout, &feature_name, reason);
        }
        return Ok(Report::with_warnings(
            DeliverOutcome {
                root: layout.root().to_path_buf(),
                preview,
                blockers: Vec::new(),
                apply_command: None,
                pushes: Vec::new(),
                land: land_results,
                checks,
                contract_results,
            },
            warnings,
        ));
    }

    refuse_already_merged(&feature_name, &manifest, &preview)?;
    refuse_blockers(&feature_name, &preview, waivers)?;
    if plan_waived && let Some(reason) = &input.no_plan {
        events::emit_plan_skipped(emitter, &feature, reason);
    }
    evidence::revalidate(&git, layout, &manifest, &preview)?;
    run_gate::recheck_no_open_pull_request(layout, &feature_name, &preview.run, &preview.repos)?;
    // The push's repo checks are interleaved with its writes, so the contract
    // scripts run first: nothing is sent unless they all verify.
    contracts::refuse_vanished_declaration(layout)?;
    let contract_results = run_approved_contracts(&git, layout, &manifest, &feature, &preview)?;
    let result = push::execute_with(
        &git,
        layout,
        &manifest,
        &feature_name,
        &feature,
        preview,
        Some(emitter),
    )
    .map(|mut report| {
        report.warnings.splice(0..0, memory_warnings);
        report.value.contract_results = contract_results;
        report
    });
    if result.is_ok()
        && let Some(reason) = &skipped
    {
        memory_gate::record_skip(layout, &feature_name, reason);
    }
    result
}

fn preview_report(
    layout: &Layout,
    input: &DeliverInput,
    preview: DeliveryPreview,
    plan_artifacts: bool,
    warnings: Vec<Warning>,
) -> Report<DeliverOutcome> {
    let apply_command = apply_command(input, &preview.fingerprint);
    Report::with_warnings(
        DeliverOutcome {
            root: layout.root().to_path_buf(),
            blockers: blockers(
                &preview,
                Waivers {
                    plan_artifacts,
                    ..Waivers::default()
                },
            ),
            preview,
            apply_command: Some(apply_command),
            pushes: Vec::new(),
            land: Vec::new(),
            checks: Vec::new(),
            contract_results: Vec::new(),
        },
        warnings,
    )
}

/// Run the triggered contracts' approved scripts, then re-read every
/// participant and the local evidence before the first write.
fn run_approved_contracts(
    git: &git::System,
    layout: &Layout,
    manifest: &Manifest,
    feature: &Feature,
    preview: &DeliveryPreview,
) -> Result<Vec<ContractResult>, Failure> {
    let roots = contracts::participant_roots(layout, manifest, feature, &preview.contracts);
    let results = contracts::run_contracts(layout, &preview.contracts, &roots)?;
    contracts::reverify(git, layout, manifest, feature, preview)?;
    evidence::revalidate(git, layout, manifest, preview)?;
    Ok(results)
}

fn refuse_descendants(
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
fn check_plan_gate(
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

fn check_fingerprint(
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
fn refuse_already_merged(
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
fn refuse_blockers(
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
fn blocker_reason(state: FeatureIntegrationState) -> String {
    match state {
        FeatureIntegrationState::Active => "work is still in progress".to_owned(),
        FeatureIntegrationState::Failed => "carries failed integration evidence".to_owned(),
        FeatureIntegrationState::Stale => "its receipt no longer matches live state".to_owned(),
        // Unreachable: blocking descendants are only ever these three.
        other => format!("its state is `{other}`"),
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/feature/deliver/mod.rs"]
mod tests;
