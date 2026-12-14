//! The provider-native instruction file at a view dir's root (see the parent
//! module's doc for what it holds).

use camino::Utf8Path;

use super::MaterialiseReport;
use crate::action::session::instructions;
use crate::domain::context::profile::{self, Resolved};
use crate::domain::context::{deferral, policy};
use crate::domain::feature::Feature;
use crate::domain::provider::Provider;
use crate::error::{Failure, Warning};
use crate::harness::config;
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

/// Write the provider-native instruction file (`CLAUDE.md` / `AGENTS.md`) at
/// the View Dir root, derived from the canonical `HALL.md`.
///
/// A discovery session's file is exactly the canonical content; a feature
/// session's file is the session bootstrap block followed by it. Both end
/// with the repository pointer section from [`repo_instructions_section`]
/// when a linked repo has an instruction file. The
/// canonical file is read directly — never the root alias — and when it is
/// missing or not a regular file, the session still opens with a warning:
/// the feature session receives only its bootstrap, the discovery session
/// receives no shared content.
///
/// The file is ephemeral per-session state — it dies with the View Dir and is
/// regenerated on every materialisation, so `connect` repairs it — and the
/// hall's own file is never modified. Bytes are compared before writing, so
/// an unchanged file is not rewritten.
pub(super) fn materialise_session_instructions(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    feature: Option<&Feature>,
    view_dir: &Utf8Path,
    profile: Option<&str>,
    report: &mut MaterialiseReport,
) -> Result<(), Failure> {
    let target = view_dir.join(provider.instruction_file());

    // Only a regular `HALL.md` counts: a symlink or directory is not the
    // canonical state, and there is no fallback to a legacy alias.
    let canonical = layout.hall_instructions();
    let hall = match fs::read_symlink(&canonical)? {
        fs::SymlinkTarget::NotASymlink if fs::is_file(&canonical)? => {
            fs::read_text(&canonical)?.unwrap_or_default()
        }
        _ => String::new(),
    };

    if hall.is_empty() {
        report.warnings.push(Warning::new(
            "instructions.canonical_unavailable",
            "hall",
            "`HALL.md` is missing or not a regular file; the session opens without the hall's              shared instructions",
        ));
    }

    let hall = view_instructions(layout, manifest, profile, &hall, report);

    let content = match feature {
        Some(feature) => {
            let plan_rel = "../../plan.md";
            let block = config::session::build_session_block(&feature.name, plan_rel);
            if hall.is_empty() {
                block
            } else {
                format!("{block}\n\n{hall}")
            }
        }
        None => hall,
    };

    let content = match repo_instructions_section(manifest, provider, view_dir) {
        Some(section) if content.is_empty() => section,
        Some(section) => format!("{}\n\n{section}", content.trim_end_matches('\n')),
        None => content,
    };

    if content.is_empty() {
        // Discovery with no canonical content: no shared instructions. A
        // stale file from an earlier materialisation is cleared.
        fs::remove_file(&target)?;
        return Ok(());
    }

    let needs_write = match fs::read_text(&target)? {
        Some(existing) => existing != content,
        None => true,
    };
    if needs_write {
        fs::write_text(&target, &content)?;
    }
    Ok(())
}

/// What the view dir carries of `hall`: no `ivar:policy` block (the hall root
/// delivers policy, once), no instruction the profile excludes, and a stub for
/// each instruction it defers.
///
/// A hall without a policy block is all policy, so the root file holds the
/// whole of it and the view dir adds nothing.
///
/// Fails open: a profile that does not resolve, or a decision that no longer
/// matches the text, leaves the content in and says so, because hiding
/// instructions on a guess is worse than loading them.
fn view_instructions(
    layout: &Layout,
    manifest: &Manifest,
    profile: Option<&str>,
    hall: &str,
    report: &mut MaterialiseReport,
) -> String {
    if hall.is_empty() {
        return String::new();
    }
    if !policy::has_policy(hall) {
        // The root file holds all of the hall, so the profile cannot filter
        // or defer any of it: say so rather than ignore it silently.
        if let Ok(resolved) =
            crate::action::context::profile::resolved_for_view(layout, manifest, profile)
            && (!resolved.on_demand.is_empty() || resolved.sources.is_some())
        {
            report.warnings.push(Warning::new(
                "context.profile_inactive",
                profile.unwrap_or_default(),
                "`HALL.md` has no policy block, so it is loaded in full: the profile's \
                 deferrals and source exclusions have no effect"
                    .to_owned(),
            ));
        }
        return String::new();
    }
    let resolved =
        match crate::action::context::profile::resolved_for_view(layout, manifest, profile) {
            Ok(resolved) => resolved,
            Err(failure) => {
                report.warnings.push(Warning::new(
                    "context.profile_unavailable",
                    profile.unwrap_or_default(),
                    format!("no instruction was filtered or deferred: {}", failure.what),
                ));
                Resolved::implicit(profile::Choice::Implicit)
            }
        };
    let deferrals: Vec<_> = resolved.on_demand.iter().map(|t| &t.value).collect();
    let applied = deferral::view("HALL.md", hall, &deferrals, &|id, class| {
        resolved.admits_source(id, class)
    });
    for (source, why) in applied.skipped {
        report.warnings.push(Warning::new(
            "context.deferral_skipped",
            source,
            format!("loaded in full, not deferred: {why}"),
        ));
    }
    applied.text
}

/// The generated `## Repository instructions` section: one absolute pointer,
/// through the view symlink, per linked repo whose root holds an instruction
/// file — the provider-native name, else the other — in manifest order.
/// `None` when no linked repo has one. The pointer goes through the symlink,
/// so it names the default branch's file before a promotion and the feature
/// worktree's after, and is regenerated with every materialisation.
fn repo_instructions_section(
    manifest: &Manifest,
    provider: Provider,
    view_dir: &Utf8Path,
) -> Option<String> {
    let pointers: Vec<String> = manifest
        .repos()
        .iter()
        .filter_map(|repo| {
            let root = view_dir.join(repo.name().as_str());
            // A path directly in the repo root: its chain is that root's file alone.
            let file = instructions::instruction_chain(
                view_dir,
                &root.join(provider.instruction_file()),
                provider,
            )
            .into_iter()
            .next()?;
            Some(format!("- `{}`: {file}\n", repo.name().as_str()))
        })
        .collect();
    if pointers.is_empty() {
        return None;
    }
    Some(format!(
        "## Repository instructions\n\nEach linked repository has its own instructions. They \
         are delivered to you as you work in the repository; read them in full before working \
         in it:\n\n{}",
        pointers.concat()
    ))
}
