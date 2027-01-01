//! The provider half of `ivar sync`: the canonical hall instructions and the
//! root aliases, the MCP config, and the shipped workflow commands —
//! materialised for a provider the hall lists, stripped for one it does not.
//!
//! The instruction topology is reconciled **once** per run through
//! [`harness::config::instructions`] — `HALL.md` plus every provider alias —
//! before the per-provider MCP/command loop. A conflict never aborts the
//! loop: the entry becomes a `Failed` line and an adoption warning, and the
//! rest of the provider work still lands.

use crate::action::skill::root_links::hall_entries;
use crate::domain::provider::Provider;
use crate::error::Warning;
use crate::harness::config::instructions;
use crate::harness::{commands, config, skills};
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

use super::{Change, Entry, record_failure, repo_names};

pub(crate) fn sync_providers(
    layout: &Layout,
    manifest: &Manifest,
    entries: &mut Vec<Entry>,
    warnings: &mut Vec<Warning>,
) {
    sync_instructions(layout, manifest, entries, warnings);
    let listed = manifest.providers().available();
    for provider in Provider::ALL {
        if listed.contains(&provider) {
            sync_provider_steps(layout, manifest, provider, entries, warnings);
            continue;
        }
        // A provider the hall does not list: report only what actually
        // changed or failed, never the no-op removal of what is already gone.
        let mut own = Vec::new();
        sync_provider_steps(layout, manifest, provider, &mut own, warnings);
        entries.extend(own.into_iter().filter(|e| e.change != Change::Unchanged));
        let shared = listed
            .iter()
            .any(|other| other.config_dir() == provider.config_dir());
        if !shared {
            prune_config_dir(layout, provider, entries, warnings);
        }
    }
}

fn sync_provider_steps(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    entries: &mut Vec<Entry>,
    warnings: &mut Vec<Warning>,
) {
    sync_mcp(layout, manifest, provider, entries, warnings);
    sync_settings(layout, manifest, provider, entries, warnings);
    sync_artifacts(layout, manifest, provider, entries, warnings);
    sync_commands(layout, manifest, provider, entries, warnings);
    sync_shipped_skills(layout, manifest, provider, entries, warnings);
}

/// Delete a removed provider's config dir (and its empty subdirectories) when
/// nothing else lives in it. Another provider's or the user's files keep it.
/// Empty subdirectories count as nothing: they hold no content to lose, and
/// ivar cannot tell the ones it created from the ones the user made.
fn prune_config_dir(
    layout: &Layout,
    provider: Provider,
    entries: &mut Vec<Entry>,
    warnings: &mut Vec<Warning>,
) {
    let dir = provider.config_dir();
    match skills::prune_if_empty(&layout.root().join(dir)) {
        Ok(true) => entries.push(Entry::new(
            provider.id(),
            format!("{dir} config dir"),
            Change::Removed,
        )),
        Ok(false) => {}
        Err(error) => record_failure(
            entries,
            warnings,
            provider.id(),
            &format!("{dir} config dir"),
            error.into(),
        ),
    }
}

/// Reconcile `HALL.md` and every provider alias through the shared
/// reconciler. Conflicts and failures become warnings — a hall whose
/// instructions could not be materialised is still a valid hall.
pub(crate) fn sync_instructions(
    layout: &Layout,
    manifest: &Manifest,
    entries: &mut Vec<Entry>,
    warnings: &mut Vec<Warning>,
) {
    match reconcile_instructions(layout, manifest) {
        Ok(changes) => {
            for change in changes {
                record_instruction_entry(&change, entries, warnings);
            }
        }
        Err(error) => {
            entries.push(Entry::new("hall", "HALL.md", Change::Failed));
            warnings.push(not_materialised_warning(&error));
        }
    }
}

/// Best-effort instruction bootstrap for `init` and `provider add`: the
/// reconciler runs once; any conflict or failure becomes a warning and never
/// rolls the command back. `ivar sync` is the repair.
pub(crate) fn materialise_instructions(layout: &Layout, manifest: &Manifest) -> Vec<Warning> {
    match reconcile_instructions(layout, manifest) {
        Ok(changes) => changes
            .into_iter()
            .filter(is_conflict)
            .map(|entry| adoption_warning(&entry))
            .collect(),
        Err(error) => vec![not_materialised_warning(&error)],
    }
}

/// The one call every instruction bootstrap shares: build the alias specs
/// from `Layout` and the manifest, and hand the reconciler the canonical path
/// and the managed block. A failure becomes a `not_materialised` warning.
fn reconcile_instructions(
    layout: &Layout,
    manifest: &Manifest,
) -> Result<Vec<instructions::Entry>, instructions::Error> {
    let aliases = crate::action::collect_instruction_aliases(layout, manifest);
    let block = config::build_block(manifest.name(), &repo_names(manifest));
    let hall_is_git = crate::git::inside_work_tree(layout.root());
    let canonical = layout.hall_instructions();
    if let Some(problem) = marker_problem(&canonical) {
        // Leave HALL.md as it is; the aliases are still reconciled.
        let mut entries = vec![instructions::Entry {
            path: canonical.clone(),
            change: instructions::Change::InvalidMarkers,
            detail: Some(problem),
        }];
        entries.extend(instructions::reconcile_aliases(
            &canonical,
            &aliases,
            hall_is_git,
        )?);
        return Ok(entries);
    }
    instructions::reconcile(&canonical, &block, &aliases, hall_is_git)
}

fn is_conflict(entry: &instructions::Entry) -> bool {
    matches!(
        entry.change,
        instructions::Change::Conflict | instructions::Change::InvalidMarkers
    )
}

/// What is wrong with the `ivar:policy` / `ivar:managed` markers of the
/// canonical file, worded for the error. `None` when it is fine, absent or
/// unreadable (the reconciler reports those itself).
fn marker_problem(canonical: &camino::Utf8Path) -> Option<String> {
    let content = crate::infra::fs::read_text(canonical).ok().flatten()?;
    let problem = crate::domain::context::policy::validate(&content).err()?;
    Some(format!(
        "HALL.md was left unchanged: {problem}; fix the markers by hand, then run `ivar sync`"
    ))
}

/// The warning for an instruction reconciliation that could not run at all.
/// The error stays internal until this action boundary, where it becomes data
/// in the returned report alongside every successful operation.
fn not_materialised_warning(error: &instructions::Error) -> Warning {
    Warning::new(
        "instructions.not_materialised",
        "hall",
        format!("hall instructions could not be materialised: {error}; run `ivar sync` to repair"),
    )
}

/// One reconciler entry as a sync report line. A conflict is a `Failed` entry
/// plus an adoption warning — nothing was written to the conflicting path.
fn record_instruction_entry(
    entry: &instructions::Entry,
    entries: &mut Vec<Entry>,
    warnings: &mut Vec<Warning>,
) {
    let (surface, label) = instruction_surface_label(entry);
    if is_conflict(entry) {
        entries.push(Entry::new(surface, label, Change::Failed));
        warnings.push(adoption_warning(entry));
        return;
    }
    entries.push(Entry::new(surface, label, entry.change.into()));
}

/// The sync surface and label for a root instruction entry: the canonical
/// file belongs to `hall`; an alias belongs to its provider.
fn instruction_surface_label(entry: &instructions::Entry) -> (String, String) {
    let name = entry.path.file_name().unwrap_or("instructions").to_owned();
    let owners: Vec<Provider> = Provider::ALL
        .into_iter()
        .filter(|provider| provider.instruction_file() == name)
        .collect();

    match owners.as_slice() {
        [] => ("hall".to_owned(), name),
        [single] => (single.id().to_owned(), format!("{name} alias")),
        // Several providers own one physical file: attributing it to the
        // first one would be arbitrary and would change meaning as the enum
        // grows. The surface is the provider layer itself.
        _ => ("providers".to_owned(), format!("{name} alias")),
    }
}

/// The warning that names a conflicting instruction entry and the way
/// forward: consolidate into `HALL.md`, remove it, rerun sync, review the
/// diff. For the canonical file it names the regular-file requirement.
fn adoption_warning(entry: &instructions::Entry) -> Warning {
    let (surface, label) = instruction_surface_label(entry);
    let detail = entry.detail.clone().unwrap_or_default();
    let code = if entry.change == instructions::Change::InvalidMarkers {
        "instructions.markers_invalid"
    } else {
        "instructions.adoption_required"
    };
    Warning::new(code, surface, format!("{label} needs a decision: {detail}"))
}

pub(crate) fn sync_mcp(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    entries: &mut Vec<Entry>,
    warnings: &mut Vec<Warning>,
) {
    let path = layout.mcp_config(&provider);
    let label = format!("{} MCP config", provider.mcp_config_path());

    let result = if manifest.providers().available().contains(&provider) {
        config::materialise_mcp(&path, provider, manifest.mcp_servers(), manifest.name())
    } else {
        config::remove_mcp(&path, provider, manifest.mcp_servers(), manifest.name())
    };

    match result {
        Ok(change) => entries.push(Entry::new(provider.id(), label, change.into())),
        Err(error) => record_failure(entries, warnings, provider.id(), &label, error.into()),
    }

    if let Some(legacy_file) = crate::providers::legacy_mcp_config(provider) {
        let legacy = layout.root().join(legacy_file);
        let label = format!("{legacy_file} MCP config");
        match config::remove_mcp(&legacy, provider, manifest.mcp_servers(), manifest.name()) {
            // `ivar` no longer writes this file: a shape it never wrote is the
            // user's business, not a failed step.
            Err(config::Error::McpKeyNotObject { .. }) => {
                entries.push(Entry::new(provider.id(), label, Change::Unchanged));
            }
            Ok(change) => entries.push(Entry::new(provider.id(), label, change.into())),
            Err(error) => record_failure(entries, warnings, provider.id(), &label, error.into()),
        }
    }
}

/// Materialise or remove the provider's settings file (`.claude/settings.json`
/// for Claude Code). Only Claude Code has a settings file today; other
/// providers skip this step.
pub(crate) fn sync_settings(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    entries: &mut Vec<Entry>,
    warnings: &mut Vec<Warning>,
) {
    // Claude Code's `settings.json` and Codex's `hooks.json` are the only
    // per-provider hook files; the others ship their hooks as artifacts.
    if provider == Provider::Codex {
        sync_codex_hooks(layout, manifest, entries, warnings);
        return;
    }
    if provider != Provider::ClaudeCode {
        return;
    }

    let path = layout.root().join(Provider::CLAUDE_SETTINGS);
    let label = format!("{} settings.json", provider.config_dir());

    let hall = manifest.name();
    let result = if manifest.providers().available().contains(&provider) {
        let allowlist = crate::domain::mcp::hall_mcp_allowlist(hall, manifest.mcp_servers());
        config::materialise_settings_with(&path, hall, &allowlist, manifest.memory_capture())
    } else {
        config::remove_settings(&path, hall)
    };

    match result {
        Ok(change) => entries.push(Entry::new(provider.id(), label, change.into())),
        Err(error) => record_failure(entries, warnings, provider.id(), &label, error.into()),
    }
}

/// Materialise or remove Codex's hooks (`.codex/hooks.json`): the guard on
/// every `PreToolUse`, the memory brief and, with capture, the capture hooks.
/// Only ivar's own handlers are touched; the user's survive either way.
fn sync_codex_hooks(
    layout: &Layout,
    manifest: &Manifest,
    entries: &mut Vec<Entry>,
    warnings: &mut Vec<Warning>,
) {
    let provider = Provider::Codex;
    let path = layout.root().join(Provider::CODEX_HOOKS);
    let label = format!("{} hooks.json", provider.config_dir());
    let result = if manifest.providers().available().contains(&provider) {
        config::materialise_codex_hooks(&path, manifest.memory_capture())
    } else {
        config::remove_codex_hooks(&path)
    };
    match result {
        Ok(change) => entries.push(Entry::new(provider.id(), label, change.into())),
        Err(error) => record_failure(entries, warnings, provider.id(), &label, error.into()),
    }
}

/// Materialise or remove managed provider artifacts (hooks, plugins).
pub(crate) fn sync_artifacts(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    entries: &mut Vec<Entry>,
    warnings: &mut Vec<Warning>,
) {
    let is_listed = manifest.providers().available().contains(&provider);
    let artifacts = crate::providers::managed_artifacts(provider);

    for artifact in artifacts {
        let path = layout.root().join(&artifact.relative_path);
        let label = format!("{} managed artifact", artifact.relative_path);

        let result = if is_listed {
            config::artifact::reconcile_managed_artifact(&path, artifact.contents)
        } else {
            config::artifact::remove_managed_artifact(&path)
        };

        match result {
            Ok(change) => entries.push(Entry::new(provider.id(), label, change.into())),
            Err(error) => record_failure(entries, warnings, provider.id(), &label, error.into()),
        }
    }

    let capture_wanted = is_listed && manifest.memory_capture();
    for artifact in crate::providers::capture_artifacts(provider) {
        let path = layout.root().join(&artifact.relative_path);
        let label = format!("{} managed artifact", artifact.relative_path);
        let result = if capture_wanted {
            config::artifact::reconcile_managed_artifact(&path, artifact.contents)
        } else {
            config::artifact::remove_managed_artifact(&path)
        };
        match result {
            Ok(change) => entries.push(Entry::new(provider.id(), label, change.into())),
            Err(error) => record_failure(entries, warnings, provider.id(), &label, error.into()),
        }
    }
}

pub(crate) fn sync_commands(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    entries: &mut Vec<Entry>,
    warnings: &mut Vec<Warning>,
) {
    let path = layout.commands_dir(&provider);
    // A provider with no commands still runs `remove`: it clears the
    // `ivar-*` files an earlier build wrote for it.
    let enabled = provider.has_commands() && manifest.providers().available().contains(&provider);
    let result = if enabled {
        commands::materialise(&path)
    } else {
        commands::remove(&path)
    };
    match result {
        Ok(changes) => {
            for change in changes {
                entries.push(Entry::new(
                    provider.id(),
                    format!("command {}", change.file_name),
                    change.change.into(),
                ));
            }
        }
        Err(error) => {
            record_failure(
                entries,
                warnings,
                provider.id(),
                "official commands",
                error.into(),
            );
        }
    }
}
pub(crate) fn materialise_commands(layout: &Layout, provider: Provider) -> Option<Warning> {
    if !provider.has_commands() {
        return None;
    }
    let path = layout.commands_dir(&provider);
    commands::materialise(&path).err().map(|error| {
        Warning::new(
            "provider.commands_not_materialised",
            provider.id(),
            format!("official commands could not be written: {error}; run `ivar sync` to repair"),
        )
    })
}

pub(crate) fn sync_shipped_skills(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    entries: &mut Vec<Entry>,
    warnings: &mut Vec<Warning>,
) {
    let path = layout.skills_dir(&provider);
    let enabled = manifest.providers().available().contains(&provider);
    let hall = hall_entries(layout, provider);
    let result = if enabled {
        skills::materialise(&path, &hall)
    } else {
        skills::remove(&path, &hall)
    };
    match result {
        Ok(changes) => {
            for change in changes {
                if change.change == skills::Change::Kept {
                    warnings.push(kept_warning(&path, provider, &change.dir_name));
                }
                entries.push(Entry::new(
                    provider.id(),
                    format!("skill {}", change.dir_name),
                    change.change.into(),
                ));
            }
        }
        Err(error) => {
            record_failure(
                entries,
                warnings,
                provider.id(),
                "shipped skills",
                error.into(),
            );
        }
    }
}

pub(crate) fn materialise_shipped_skills(layout: &Layout, provider: Provider) -> Vec<Warning> {
    let path = layout.skills_dir(&provider);
    match skills::materialise(&path, &hall_entries(layout, provider)) {
        Ok(changes) => changes
            .iter()
            .filter(|change| change.change == skills::Change::Kept)
            .map(|change| kept_warning(&path, provider, &change.dir_name))
            .collect(),
        Err(error) => vec![Warning::new(
            "provider.skills_not_materialised",
            provider.id(),
            format!("shipped skills could not be written: {error}; run `ivar sync` to repair"),
        )],
    }
}

/// A shipped skill that was not written because a hall skill's own folder is
/// at its path.
fn kept_warning(skills_dir: &camino::Utf8Path, provider: Provider, dir_name: &str) -> Warning {
    let path = skills_dir.join(dir_name);
    Warning::new(
        "skill.sync.root_conflict",
        format!("{dir_name}@{}", provider.id()),
        format!(
            "`{path}` is a hall skill's own folder, so the shipped `{dir_name}` was not written there; rename your skill, or delete the folder if it is an older shipped copy, then run `ivar sync`"
        ),
    )
}
