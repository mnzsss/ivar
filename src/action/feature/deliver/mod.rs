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
mod pull_request;
mod push;
mod refusals;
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
use crate::action::linear;
use crate::action::memory::delivery::Emitter;
use crate::action::plan::identity::PlanIdentity;
use crate::action::read_manifest;
use crate::domain::delivery_event::DeliveryScope;
use crate::domain::feature::{
    DeliveryAction, DeliveryMode, DeliveryPreview, DeliveryTreeBlocker, Feature, Gate,
    MemoryReviewGate, RunGate,
};
use crate::domain::name::FeatureName;
use crate::error::{Failure, FixAction, Outcome, Report, Warning};
use crate::git;
use crate::infra::git_url::hide_credentials;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

use preview::{Waivers, apply_command, blockers, fingerprint_for, plan_gate_state};
use refusals::{
    blocker_reason, check_fingerprint, check_plan_gate, refuse_already_merged, refuse_blockers,
    refuse_descendants,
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
        let mut report = preview_report(layout, &input, preview, plan_artifacts, memory_warnings);
        match unchanged_in_linear(ctx, layout, &feature_name) {
            Ok(unchanged) => report.warnings.extend(unchanged.into_notices()),
            Err(failure) => report
                .value
                .blockers
                .push(linear_blocker(&feature_name, &failure)),
        }
        return Ok(report);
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
    let unchanged = unchanged_in_linear(ctx, layout, &feature_name)?;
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
        warnings.extend(unchanged.record(layout, &feature_name)?);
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
        Some(push::Applying {
            emitter,
            linear: unchanged,
        }),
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

/// Refuse a feature planned in Linear whose text moved since its approval.
fn unchanged_in_linear(
    ctx: &Ctx,
    layout: &Layout,
    feature: &FeatureName,
) -> Result<linear::Unchanged, Failure> {
    linear::require_unchanged(ctx, layout, feature, Gate::Plan, "feature deliver")
}

/// The preview has room for one sentence, so it says where the difference is.
fn linear_blocker(feature: &FeatureName, failure: &Failure) -> String {
    let blocker = format!("{} (`{}`)", failure.what, failure.code);
    if failure.code != "linear.changed" {
        return blocker;
    }
    format!("{blocker}: `ivar plan refresh {feature} --check` shows the difference")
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

#[cfg(test)]
#[path = "../../../../tests/unit/action/feature/deliver/mod.rs"]
mod tests;
