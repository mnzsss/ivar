//! View Dir materialisation: the shared core for `session start`, `session
//! connect`, and `session convert`.
//!
//! A **View Dir** is the single directory an agent session works in: one
//! symlink per registered repo (promoted repos point at their feature
//! worktree; the rest at their base view — the root feature's declared base
//! branch worktree, a parent's feature worktree, or the read-only
//! default-branch worktree, see [`base_view`]), a real per-session harness
//! config dir, and — for feature sessions — the session bootstrap
//! instructions materialised.
//!
//! Materialisation never touches git: the base worktrees it links are
//! created and fast-forwarded beforehand by [`base_view::prepare`]
//! (`session start`/`connect`/`convert`), so `feature promote` and
//! `feature rename` re-link without a fetch.
//!
//! # The harness config dir is real, never a symlink
//!
//! Per-session harness state such as `settings.json` lands inside
//! `<view_dir>/<config_dir>/`. This used to symlink that whole directory in
//! from the hall under the name `.config`: wrong on two counts. Claude Code
//! reads `.claude/`, never `.config/`, and nothing in this crate sets
//! `CLAUDE_CONFIG_DIR`, so the hall's standing config — including the shipped
//! `/ivar-*` commands — never reached a session's agent at all. A symlinked
//! directory would also send per-session `settings.json` into `hall/.claude`
//! itself.
//!
//! A real directory keeps per-session state per-session. Only `commands/`
//! inside it is symlinked back to the hall — via [`Layout::commands_dir`],
//! not a hardcoded path, so the mapping from provider to dotdir stays in one
//! place — so the hall's shipped commands still reach the agent.
//!
//! For claude-code, `settings.json` inside the real config dir is a symlink to
//! the hall's own `.claude/settings.json` (the file only). Claude Code reads
//! project settings only from the session's cwd, so without it the hall's
//! hooks never reach a view. A link rather than a copy keeps the file under the
//! hall's write protection, so an agent cannot remove its own guard hook.
//!
//! The config dir follows the **session's own provider**, never the hall's
//! default: a relay from Claude Code to OpenCode materialises `.opencode/`
//! and OpenCode's commands, not the default provider's. That is what a relay
//! session actually launches with.
//!
//! # Instruction files are derived from `HALL.md`, never from an alias
//!
//! Every view dir receives the provider-native instruction file
//! (`CLAUDE.md` / `AGENTS.md`) at its root, derived from the hall's
//! canonical `HALL.md` — never from the root alias, whose bytes and target
//! are irrelevant here:
//!
//! - a discovery session's file is the `HALL.md` content **without its
//!   `ivar:policy` blocks**, filtered by the session's profile (excluded
//!   instructions dropped, deferred ones stubbed): the hall root's generated
//!   `CLAUDE.md` / `AGENTS.md` delivers the policy once, to every session
//!   under the root, and a profile cannot filter what a parent directory
//!   loads. A hall with no policy block is all policy, so the root file holds
//!   it all and this file adds nothing of `HALL.md`;
//! - a feature session's file is the session bootstrap block, two newlines,
//!   then that content;
//! - either is followed by a generated `## Repository instructions` section
//!   listing `<view>/<repo>/<file>` for each linked repo whose root has an
//!   instruction file (provider-native name, else the other), in manifest
//!   order — omitted when none has one.
//!
//! The file is ephemeral — it dies with the View Dir — and regenerated on
//! every materialisation, so `session connect` repairs it. The hall's own
//! `HALL.md` is never modified. When `HALL.md` is absent or not a regular
//! file, the session still opens with a warning
//! (`instructions.canonical_unavailable`): a feature session receives only
//! its bootstrap, a discovery session receives no shared content. There is
//! no deliberate fallback to a legacy alias.
//!
//! # Idempotent, by comparison not by bookkeeping
//!
//! Every entry is replaced only when it changed ([`fs::replace_symlink_if_changed`],
//! byte comparison before writing the instruction file), so re-running this on
//! every `session connect` is a no-op when nothing drifted, and never renames a
//! symlink that already points at the right place (each rename opens a
//! transient resolution race — see `infra::fs`).

use std::collections::BTreeSet;

use camino::Utf8Path;

use crate::action::session::{base_view, instructions, repo_skills};
use crate::domain::context::profile::{self, Resolved};
use crate::domain::context::{deferral, policy, tool_filter};
use crate::domain::feature::Feature;
use crate::domain::provider::Provider;
use crate::domain::session::SessionState;
use crate::error::{Failure, Warning};
use crate::harness::config;
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

/// What view-dir materialisation found worth reporting without failing the
/// session: the canonical `HALL.md` being unavailable, for example.
#[derive(Debug, Default)]
pub(crate) struct MaterialiseReport {
    /// Anything that needs attention but must not stop the session opening.
    pub warnings: Vec<Warning>,
}

/// Materialise `view_dir` for `feature`/`provider`: one symlink per registered
/// repo, a real per-session harness config dir with the hall's `commands/`
/// symlinked back in, the provider-native instruction file derived from
/// `HALL.md`, and — for a feature session — the bootstrap instructions written.
///
/// For a **feature session** (`feature: Some`), a promoted repo is symlinked
/// to its feature worktree (writable). Every other repo is symlinked to the
/// worktree [`base_view::resolve_on_disk`] names: the root feature's base
/// branch worktree or the default-branch worktree, both guarded read-only
/// (write bits cleared on the root; kernel-enforced under the Linux
/// sandbox), or the nearest promoting ancestor's feature worktree, whose
/// write bits are left alone — the session is kept out of it by the write
/// guard and the sandbox, not by chmod. For a **discovery session**
/// (`feature: None`), every repo is a read-only default-branch worktree.
///
/// `provider` is the session's own provider — what the session actually runs
/// (or ran) under — not the hall's default. It decides which config dir and
/// which instruction file the View Dir gets.
///
/// A repo whose worktree is missing is skipped with the rest still linked —
/// the session should still open for the repos that are there.
///
/// Each linked repo's own skills (`.omp/skills`, `.agents/skills`,
/// `.claude/skills`, `.opencode/skills`) are projected into the config dir's
/// `skills/`, linked through the repo symlink so promotion retargets them; a
/// name the hall or the user already uses is prefixed `<repo>--<name>` instead
/// of shadowing it. A feature session projects only the repos it works on
/// (promoted by the feature or an ancestor), plus the hall skills scoped to
/// them with `repos:`; a discovery session projects every repo and every
/// scoped hall skill.
pub(crate) fn materialise(
    layout: &Layout,
    manifest: &Manifest,
    feature: Option<&Feature>,
    provider: Provider,
    view_dir: &Utf8Path,
) -> Result<MaterialiseReport, Failure> {
    let recorded = SessionState::read(view_dir)
        .ok()
        .flatten()
        .and_then(|state| state.profile);
    materialise_under(
        layout,
        manifest,
        feature,
        provider,
        view_dir,
        recorded.as_deref(),
    )
}

/// [`materialise`] under the context profile `profile` (`None` is the implicit
/// `all`) instead of the one the view dir's record holds: `session start`
/// writes the record after the view, and a switch writes it after too.
///
/// The profile decides which instruction sources the generated instruction
/// file defers behind a stub.
pub(crate) fn materialise_under(
    layout: &Layout,
    manifest: &Manifest,
    feature: Option<&Feature>,
    provider: Provider,
    view_dir: &Utf8Path,
    profile: Option<&str>,
) -> Result<MaterialiseReport, Failure> {
    fs::ensure_dir(view_dir)?;

    // The scratch dir: where an agent's temporary and working files belong.
    // Inside the view dir, so it is already in the session's writable set and
    // `ivar session stop` takes it away with everything else. Created here
    // rather than on demand because the guard's denial message names it, and
    // a path named in a message has to exist.
    fs::ensure_dir(&Layout::session_scratch(view_dir))?;

    // The repos this session works on: promoted by the feature or an ancestor.
    // `None` for a discovery session, which has no repo in focus.
    let mut focus: Option<BTreeSet<String>> = feature.map(|_| BTreeSet::new());
    for repo in manifest.repos() {
        // `guard`: whether this session clears the worktree's write bits.
        // A promoted repo is the session's own (writable); an unpromoted one
        // is viewed at its base (see `base_view`), guarded read-only unless
        // that base is a parent's feature worktree — the parent writes there,
        // so its bits are never touched (Landlock and the guard hook still
        // keep this session out of it).
        let (worktree, guard) = match feature {
            Some(feature) if feature.is_promoted(repo.name()) => {
                focus
                    .get_or_insert_default()
                    .insert(repo.name().as_str().to_owned());
                (layout.repo_worktree(repo.name(), &feature.branch), false)
            }
            Some(feature) => {
                let (view, worktree) = base_view::resolve_on_disk(layout, repo, feature)?;
                if matches!(view, base_view::BaseView::Parent { .. }) {
                    focus
                        .get_or_insert_default()
                        .insert(repo.name().as_str().to_owned());
                }
                (worktree, view.guards_read_only())
            }
            None => (
                layout.repo_worktree(repo.name(), repo.default_branch()),
                true,
            ),
        };
        if !fs::is_dir(&worktree)? {
            continue;
        }
        let link = view_dir.join(repo.name().as_str());
        // Replace only when the target changed: the view dir is re-materialised
        // on every connect, and an unchanged link must not be renamed (each
        // rename opens a transient resolution race — see `infra::fs`).
        fs::replace_symlink_if_changed(&worktree, &link)?;
        if guard {
            fs::clear_write_bits(&worktree)?;
        }
    }

    // The harness config dir — `.claude/` for claude-code, `.opencode/` for
    // opencode, `.omp/` for omp — is a real directory inside the view dir, never
    // a symlink to the hall's own (see the module doc for why). Surfaces
    // declared by the provider (commands, plus hooks for OMP) are symlinked
    // back in, so the hall's catalog and hooks reach the agent. It follows
    // the session's provider, not the hall's default — a relay must
    // materialise the config of the provider it relays to.
    let config_dir = view_dir.join(provider.config_dir());
    fs::ensure_dir(&config_dir)?;

    for projection in crate::providers::session_projections(provider) {
        let hall_source = layout.root().join(&projection.hall_source);
        if fs::is_dir(&hall_source)? {
            let dest_link = config_dir.join(&projection.config_relative_dest);
            if let Some(parent) = dest_link.parent() {
                fs::ensure_dir(parent)?;
            }
            fs::replace_symlink_if_changed(&hall_source, &dest_link)?;
        }
    }
    // Codex loads `config.toml` and `hooks.json` from this dir as well as the
    // hall root's, the closest winning, and nothing is projected into it, so
    // it stays empty and read-only: the guard denies those names here too,
    // and this keeps a shell write out as well.
    if provider == Provider::Codex {
        fs::clear_write_bits(&config_dir)?;
    }

    let mut report = MaterialiseReport::default();
    materialise_session_settings(layout, provider, view_dir, &mut report);
    materialise_tool_filters(layout, manifest, provider, view_dir, profile, &mut report);
    super::agents::materialise(
        layout,
        manifest,
        provider,
        view_dir,
        profile,
        &mut report,
        |layout| crate::providers::require_project_trusted(layout.root()),
    );
    materialise_repo_skills(
        layout,
        manifest,
        provider,
        view_dir,
        focus.as_ref(),
        profile,
        &mut report,
    );
    materialise_session_instructions(
        layout,
        manifest,
        provider,
        feature,
        view_dir,
        profile,
        &mut report,
    )?;
    // Opening a session is the first command most halls run after an
    // upgrade, so it finishes the split; a legacy database still held by an
    // older ivar must not keep the session from opening.
    if let Err(failure) = crate::action::graph::graph_db_path(layout) {
        report.warnings.push(Warning::new(
            "memory.split_deferred",
            layout.memory_db().as_str(),
            failure.what,
        ));
    }

    Ok(report)
}

/// Link the view's `.claude/settings.json` (the file only) to the hall's.
/// Claude Code reads project settings only from `<cwd>/.claude/settings.json`,
/// so without this the guard and its instruction slices never run in a
/// session. A link, not a copy: the hall file is protected from agent writes
/// (`Layout::guard_protected_paths`, the sandbox), so an agent cannot remove
/// its own guard hook. It also carries the user's hall-level settings.
/// Never fails the session: a missing hall file or a failed link is a warning.
fn materialise_session_settings(
    layout: &Layout,
    provider: Provider,
    view_dir: &Utf8Path,
    report: &mut MaterialiseReport,
) {
    if provider.config_owner() != Provider::ClaudeCode {
        return;
    }
    let hall_settings = layout.root().join(Provider::CLAUDE_SETTINGS);
    let link = view_dir.join(Provider::CLAUDE_SETTINGS);
    match fs::is_file(&hall_settings) {
        Ok(true) => {
            if let Err(error) = fs::replace_symlink_if_changed(&hall_settings, &link) {
                report.warnings.push(Warning::new(
                    "settings.view_unlinked",
                    link.as_str(),
                    format!("hall settings not linked; the guard will not run in this session: {error}"),
                ));
            }
        }
        Ok(false) => report.warnings.push(Warning::new(
            "settings.hall_missing",
            hall_settings.as_str(),
            "the hall has no `.claude/settings.json` (run `ivar sync`); the guard will not run in this session",
        )),
        Err(error) => report.warnings.push(Warning::new(
            "settings.hall_missing",
            hall_settings.as_str(),
            format!("the hall's `.claude/settings.json` is unreadable; the guard will not run in this session: {error}"),
        )),
    }
}

/// Write the session's MCP tool filters where its harness reads them: the
/// server's own `tools` from `ivar.json`, narrowed by the profile.
///
/// Claude Code gets `disallowedTools` in the view's `.claude/settings.local.json`,
/// Codex gets `enabled_tools` / `disabled_tools` per server in the view's
/// `.codex/config.toml` (and only when it trusts the hall, since it loads
/// project config from nothing else). Only ivar's own entries are touched. A
/// server the harness cannot filter is reported `unsupported`, never filtered
/// by guesswork.
///
/// A filter is visibility, not permission: the guard still decides what runs.
/// A profile that does not resolve fails open and warns. Codex's entries are
/// cleared when the hall is untrusted; T3, OpenCode and Omp have no file ivar
/// writes, so there is nothing to clear.
fn materialise_tool_filters(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    view_dir: &Utf8Path,
    profile: Option<&str>,
    report: &mut MaterialiseReport,
) {
    materialise_tool_filters_trusting(
        layout,
        manifest,
        provider,
        view_dir,
        profile,
        report,
        |layout| crate::providers::require_project_trusted(layout.root()),
    );
}

/// [`materialise_tool_filters`] with the Codex trust check passed in.
fn materialise_tool_filters_trusting(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    view_dir: &Utf8Path,
    profile: Option<&str>,
    report: &mut MaterialiseReport,
    codex_trust: impl FnOnce(&Layout) -> Result<(), Failure>,
) {
    let resolved =
        match crate::action::context::profile::resolved_for_view(layout, manifest, profile) {
            Ok(resolved) => resolved,
            Err(failure) => {
                report.warnings.push(Warning::new(
                    "context.tool_filter_unavailable",
                    view_dir.as_str(),
                    format!(
                        "the profile's tool filters were not applied: {}",
                        failure.what
                    ),
                ));
                Resolved::implicit(profile::Choice::Implicit)
            }
        };
    let hall = manifest.name();
    let filters = tool_filter::effective(manifest.mcp_servers(), &resolved, hall);
    let mut warn = |code: &'static str, server: &str, what: String| {
        report.warnings.push(Warning::new(code, server, what));
    };
    let outcome = match provider {
        Provider::ClaudeCode => {
            let (rules, unsupported) = tool_filter::claude_rules(&filters);
            for server in unsupported {
                warn(
                    "context.tool_filter_unsupported",
                    &server,
                    format!(
                        "Claude Code has no allow-only mechanism that excludes tools added later, so `{server}`'s `allow` list is not applied and its tools stay visible (the `allow` may come from combining the server's own `tools` with the profile's selection: a profile `allow` over a `deny` base becomes an allow list)"
                    ),
                );
            }
            let local_settings = view_dir.join(Provider::CLAUDE_LOCAL_SETTINGS);
            // The write must not fail open on a read-only `.claude` dir.
            let lifted = match local_settings.parent() {
                Some(dir) => {
                    fs::restore_write_bits(dir).map_err(|source| config::Error::Artifact {
                        path: dir.to_path_buf(),
                        source,
                    })
                }
                None => Ok(()),
            };
            lifted.and_then(|()| {
                config::materialise_claude_tool_filters(&local_settings, hall, &rules)
            })
        }
        Provider::Codex => {
            // An untrusted hall gets no filter, and what an earlier
            // materialisation wrote is cleared, so it cannot go stale.
            let mut applied: &[tool_filter::ServerFilter] = &filters;
            if !filters.is_empty()
                && let Err(failure) = codex_trust(layout)
            {
                for filter in &filters {
                    warn(
                        "context.tool_filter_not_applied",
                        &filter.server,
                        format!(
                            "Codex loads project config only from a trusted project, so the tool filter for `{}` is not applied: {}",
                            filter.server, failure.what
                        ),
                    );
                }
                applied = &[];
            }
            write_codex_tool_filters(provider, view_dir, hall, applied, report)
        }
        Provider::T3 | Provider::OpenCode | Provider::Omp => {
            for filter in &filters {
                warn(
                    "context.tool_filter_unsupported",
                    &filter.server,
                    format!(
                        "{} has no verified native tool filter, so `{}` is not filtered",
                        provider.id(),
                        filter.server
                    ),
                );
            }
            return;
        }
    };
    if let Err(error) = outcome {
        report.warnings.push(Warning::new(
            "context.tool_filter_unwritten",
            view_dir.as_str(),
            format!("the tool filters were not written: {error}"),
        ));
    }
}

/// Write `applied` into the view's read-only Codex config dir: lift the
/// guard, write, put it back. A failure to put it back is a warning, since
/// that dir is what keeps the agent from lifting the filter.
fn write_codex_tool_filters(
    provider: Provider,
    view_dir: &Utf8Path,
    hall: &crate::domain::name::HallName,
    applied: &[tool_filter::ServerFilter],
    report: &mut MaterialiseReport,
) -> Result<config::Change, config::Error> {
    let config_dir = view_dir.join(provider.config_dir());
    // Still read-only on failure: nothing was written, so nothing to re-guard.
    fs::restore_write_bits(&config_dir).map_err(|source| config::Error::Artifact {
        path: config_dir.clone(),
        source,
    })?;
    let result =
        config::materialise_codex_tool_filters(&config_dir.join("config.toml"), hall, applied);
    if let Err(error) = fs::clear_write_bits(&config_dir) {
        report.warnings.push(Warning::new(
            "context.tool_filter_unguarded",
            config_dir.as_str(),
            format!(
                "the view's Codex config dir could not be made read-only again, so the agent could lift the tool filter: {error}"
            ),
        ));
    }
    result
}

/// Project the skills each linked repo ships, and the hall's own skills
/// filtered by the session's profile, into the session's skills dir (see
/// `repo_skills`). Never fails the session: any error becomes a warning.
///
/// A profile that does not resolve fails open, as for instructions: hiding
/// skills on a guess is worse than showing them.
fn materialise_repo_skills(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    view_dir: &Utf8Path,
    focus: Option<&BTreeSet<String>>,
    profile: Option<&str>,
    report: &mut MaterialiseReport,
) {
    let resolved =
        match crate::action::context::profile::resolved_for_view(layout, manifest, profile) {
            Ok(resolved) => resolved,
            Err(failure) => {
                report.warnings.push(Warning::new(
                    "context.skill_filter_unavailable",
                    view_dir.as_str(),
                    format!("no skill was filtered: {}", failure.what),
                ));
                Resolved::implicit(profile::Choice::Implicit)
            }
        };
    let admit = |id: &str| resolved.skills.as_ref().is_none_or(|t| t.value.admits(id));
    let home = match crate::providers::user_home() {
        Ok(home) => Some(home),
        Err(failure) => {
            report.warnings.push(Warning::new(
                "skill.repo_home_unavailable",
                view_dir.as_str(),
                format!("user skill dirs not checked for name collisions: {failure}"),
            ));
            None
        }
    };
    match repo_skills::materialise(
        layout,
        manifest,
        provider,
        view_dir,
        home.as_deref(),
        focus,
        &admit,
    ) {
        Ok(warnings) => report.warnings.extend(warnings),
        Err(failure) => report.warnings.push(Warning::new(
            "skill.repo_unreadable",
            view_dir.as_str(),
            format!("repo skills not projected: {failure}"),
        )),
    }
}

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
fn materialise_session_instructions(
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

#[cfg(test)]
#[path = "../../../tests/unit/action/session/view_split.rs"]
mod tests;
