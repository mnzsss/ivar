use super::*;
use crate::domain::context::root_file::{self, RootFile};

// Shipped workflow commands: a missing or modified official command is a
// problem worth naming, but a *convenience* one — it never changes hall
// health and never blocks session start. `ivar sync` is the repair.
pub(super) fn diagnose_provider_commands(manifest: &Manifest, layout: &Layout) -> Vec<Finding> {
    let mut findings = Vec::new();
    for provider in Provider::ALL {
        let enabled =
            provider.has_commands() && manifest.providers().available().contains(&provider);
        let dir = layout.commands_dir(&provider);
        match commands::inspect(&dir, enabled) {
            Ok(inspections) => {
                for inspection in inspections {
                    if let Some(diagnosis) = command_diagnosis(provider, &inspection, enabled) {
                        findings.push(diagnosis);
                    }
                }
            }
            Err(error) => findings.push(Finding::new(
                "provider.commands_inspect_failed",
                provider.to_string(),
                format!("could not inspect {provider}'s workflow commands: {error}"),
                "Run `ivar sync` to reconcile them.".to_owned(),
            )),
        }
    }
    findings
}

// Shipped workflow skills: a missing or modified official skill is a
// problem worth naming, but a *convenience* one — it never changes hall
// health and never blocks session start. `ivar sync` is the repair.
pub(super) fn diagnose_provider_skills(manifest: &Manifest, layout: &Layout) -> Vec<Finding> {
    let mut findings = Vec::new();
    for provider in Provider::ALL {
        let enabled = manifest.providers().available().contains(&provider);
        let dir = layout.skills_dir(&provider);
        match skills::inspect(&dir, enabled) {
            Ok(inspections) => {
                for inspection in inspections {
                    if let Some(diagnosis) = skill_diagnosis(provider, &inspection, enabled) {
                        findings.push(diagnosis);
                    }
                }
            }
            Err(error) => findings.push(Finding::new(
                "provider.skills_inspect_failed",
                provider.to_string(),
                format!("could not inspect {provider}'s workflow skills: {error}"),
                "Run `ivar sync` to reconcile them.".to_owned(),
            )),
        }
    }
    findings
}

// Root instruction topology: `HALL.md` and every provider alias. Each
// non-current state is one finding — every applicable one in a single
// run. `ivar sync` repairs the automatic cases; an enabled regular alias
// is preserved by design, so its fix is the human adoption checklist.
pub(super) fn diagnose_instructions(
    manifest: &Manifest,
    layout: &Layout,
    hall_is_git: bool,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    let aliases = crate::action::collect_instruction_aliases(layout, manifest);
    let block = build_block(
        manifest.name(),
        &manifest
            .repos()
            .iter()
            .map(|repo| repo.name().clone())
            .collect::<Vec<_>>(),
    );
    // Only a hall that declares profiles expects instruction filtering, so only
    // there is its absence worth a line.
    let has_profiles = !manifest.context_profiles().profiles.is_empty()
        || crate::store::local_overlay::read(layout).is_ok_and(|local| !local.profiles.is_empty());
    if has_profiles
        && let Ok(Some(hall)) = crate::infra::fs::read_text(&layout.hall_instructions())
        && root_file::root_file(&hall) == RootFile::Full
    {
        findings.push(Finding::new(
            "instructions.filtering_unavailable",
            "HALL.md",
            "`HALL.md` has no `ivar:policy` block, so all of it is policy and a profile cannot \
             filter the hall instructions (unavailable, not zero)",
            "Wrap the standing rules in an `ivar:policy` block; the rest of `HALL.md` can then \
             be filtered by a profile.",
        ));
    }
    match instructions::inspect(&layout.hall_instructions(), &block, &aliases) {
        Ok(inspections) => {
            for inspection in inspections {
                if let Some(diagnosis) = instruction_diagnosis(&inspection, hall_is_git) {
                    findings.push(diagnosis);
                }
            }
        }
        Err(error) => findings.push(Finding::new(
            "instructions.inspect_failed",
            "HALL.md",
            format!("could not inspect the hall instructions: {error}"),
            "Run `ivar sync` to reconcile them.".to_owned(),
        )),
    }
    findings
}

/// One diagnosis for a command file that is not in its target state.
///
/// Every finding says `ivar sync` repairs it — it does — except
/// `legacy_command_modified`, where sync preserves the customized file by
/// design, so the way out is the user reviewing it and renaming or removing
/// it themselves.
fn command_diagnosis(
    provider: Provider,
    inspection: &CommandInspection,
    enabled: bool,
) -> Option<Finding> {
    let file_name = inspection.path.file_name().unwrap_or("file");
    match inspection.integrity {
        CommandIntegrity::Current => None,
        CommandIntegrity::Missing => Some(Finding::new(
            "provider.command_missing",
            inspection.path.to_string(),
            format!(
                "{provider}'s `/ivar-{}` command is missing (`{file_name}`)",
                inspection.id
            ),
            "Run `ivar sync` to restore it.".to_owned(),
        )),
        CommandIntegrity::Modified => Some(Finding::new(
            "provider.command_modified",
            inspection.path.to_string(),
            format!(
                "{provider}'s `/ivar-{}` command has been modified (`{file_name}`)",
                inspection.id
            ),
            "Run `ivar sync` to restore it.".to_owned(),
        )),
        CommandIntegrity::LegacyModified => Some(Finding::new(
            "provider.legacy_command_modified",
            inspection.path.to_string(),
            format!("{provider}'s legacy `{file_name}` command was customised and is preserved"),
            "Review it, then rename or remove it — `ivar sync` keeps it by design.".to_owned(),
        )),
        CommandIntegrity::Stale => Some(Finding::new(
            "provider.command_stale",
            inspection.path.to_string(),
            if enabled {
                format!("{provider}'s `{file_name}` is not an ivar-shipped command")
            } else {
                format!("{provider} is no longer listed, but its `{file_name}` command remains")
            },
            "Run `ivar sync` to remove it.".to_owned(),
        )),
    }
}

/// One diagnosis for a skill directory or file that is not in its target state.
fn skill_diagnosis(
    provider: Provider,
    inspection: &SkillInspection,
    enabled: bool,
) -> Option<Finding> {
    let file_name = inspection.path.file_name().unwrap_or("file");
    match inspection.integrity {
        SkillIntegrity::Current => None,
        SkillIntegrity::Missing => Some(Finding::new(
            "provider.skill_missing",
            inspection.path.to_string(),
            format!(
                "{provider}'s `ivar-{}` skill is missing (`{}`)",
                inspection.id, inspection.path
            ),
            "Run `ivar sync` to restore it.".to_owned(),
        )),
        SkillIntegrity::Modified => Some(Finding::new(
            "provider.skill_modified",
            inspection.path.to_string(),
            format!(
                "{provider}'s `ivar-{}` skill has been modified (`{}`)",
                inspection.id, inspection.path
            ),
            "Run `ivar sync` to restore it.".to_owned(),
        )),
        SkillIntegrity::Stale => Some(Finding::new(
            "provider.skill_stale",
            inspection.path.to_string(),
            if enabled {
                format!("{provider}'s `{file_name}` is not an ivar-shipped skill")
            } else {
                format!(
                    "{provider} is no longer listed, but its `ivar-{}` skill remains",
                    inspection.id
                )
            },
            "Run `ivar sync` to remove it.".to_owned(),
        )),
        SkillIntegrity::Obsolete => Some(Finding::new(
            "provider.skill_obsolete",
            inspection.path.to_string(),
            format!(
                "{provider}'s `{file_name}` in the reserved `ivar-*` skill namespace is not recognised"
            ),
            "Run `ivar sync` to remove it.".to_owned(),
        )),
    }
}

/// One diagnosis for a root instruction entry that is not in its target
/// state.
///
/// Automatic cases all say `ivar sync` repairs them. An enabled provider's
/// regular alias is the exception — sync preserves it by design, so the way
/// out is the human adoption checklist. A disabled provider's leftover entry
/// is removed by sync, and the finding says so explicitly, including the
/// regular-file case.
fn instruction_diagnosis(
    inspection: &instructions::Inspection,
    hall_is_git: bool,
) -> Option<Finding> {
    let name = inspection.path.file_name().unwrap_or("instructions");
    match inspection.integrity {
        instructions::Integrity::Current => None,
        instructions::Integrity::Missing => {
            let code = if name == instructions::CANONICAL_FILE {
                "instructions.canonical_missing"
            } else {
                "instructions.alias_missing"
            };
            Some(Finding::new(
                code,
                name,
                format!("`{name}` is missing"),
                "Run `ivar sync` to create it.".to_owned(),
            ))
        }
        instructions::Integrity::NotRegular => Some(Finding::new(
            "instructions.canonical_not_regular",
            name,
            format!("`{name}` exists but is not a regular file"),
            "Replace it with a regular file, then run `ivar sync`.".to_owned(),
        )),
        instructions::Integrity::ManagedBlockMissing => Some(Finding::new(
            "instructions.managed_block_missing",
            name,
            format!("`{name}` has no ivar-managed block"),
            "Run `ivar sync` to add it.".to_owned(),
        )),
        instructions::Integrity::ManagedBlockStale => Some(Finding::new(
            "instructions.managed_block_stale",
            name,
            format!("`{name}`'s managed block does not match ivar.json"),
            "Run `ivar sync` to update it.".to_owned(),
        )),
        instructions::Integrity::AliasIsRegular => {
            let remedy = if hall_is_git {
                "Consolidate its instructions into `HALL.md`, remove it, \
                 run `ivar sync`, and review the git diff."
            } else {
                "Consolidate its instructions into `HALL.md`, remove it, then run `ivar sync`."
            };
            Some(Finding::new(
                "instructions.alias_regular",
                name,
                format!("`{name}` is a regular file; ivar preserves it by design"),
                remedy.to_owned(),
            ))
        }
        instructions::Integrity::AliasBroken => Some(Finding::new(
            "instructions.alias_broken",
            name,
            format!("`{name}` is a symlink whose target is missing"),
            "Run `ivar sync` to point it at `HALL.md`.".to_owned(),
        )),
        instructions::Integrity::AliasWrongTarget => Some(Finding::new(
            "instructions.alias_wrong_target",
            name,
            format!("`{name}` points somewhere other than `HALL.md`"),
            "Run `ivar sync` to point it at `HALL.md`.".to_owned(),
        )),
        instructions::Integrity::AliasGeneratedStale => Some(Finding::new(
            "instructions.alias_generated_stale",
            name,
            format!("`{name}` does not match the policy blocks of `HALL.md`"),
            "Run `ivar sync` to regenerate it.".to_owned(),
        )),
        instructions::Integrity::DisabledAliasPresent => Some(Finding::new(
            "instructions.disabled_alias_present",
            name,
            format!("`{name}` remains but its provider is no longer available"),
            "Run `ivar sync` — it removes the entry, including a regular file.".to_owned(),
        )),
    }
}

/// Runs `t3` only for a hall that lists it. The probe path is never a T3 project, so a
/// reachable server answers `ProjectNotFoundError`; the stopped-server answer is not
/// measured and is treated as any other non-answer.
pub(super) fn diagnose_t3_host(manifest: &Manifest, layout: &Layout) -> Vec<Finding> {
    if !manifest.providers().available().contains(&Provider::T3) {
        return Vec::new();
    }
    let never_a_project = layout.ivar_dir().join("doctor-probe");
    match providers::t3::host::probe(&never_a_project) {
        providers::t3::host::Probe::Ready => Vec::new(),
        providers::t3::host::Probe::Missing => vec![Finding::new(
            "t3.binary_missing",
            "t3",
            "`t3` is listed as a provider but is not installed or does not run".to_owned(),
            "Install T3 Code and put `t3` on PATH, or run `ivar provider remove t3`.".to_owned(),
        )],
        providers::t3::host::Probe::Outdated(found) => vec![Finding::new(
            "t3.version_unsupported",
            "t3",
            providers::t3::host::unsupported_summary(&found),
            providers::t3::host::VERSION_ADVICE.to_owned(),
        )],
        providers::t3::host::Probe::Unreachable(reason) => vec![Finding::new(
            "t3.server_unreachable",
            "t3",
            format!("T3 Code did not answer: {reason}"),
            "Start the T3 Code desktop app, then run `ivar doctor` again.".to_owned(),
        )],
    }
}

pub fn diagnose_mcp_auth(
    manifest: &Manifest,
    state_of: &dyn Fn(&McpServerDef, Provider, &str) -> CredentialState,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    let hall = manifest.name().as_str();

    for server in manifest.mcp_servers() {
        let requirement = server.auth_requirement();
        if requirement == AuthRequirement::NotApplicable {
            continue;
        }
        let materialised = format!("{hall}-{}", server.name);
        // Every server is proxied: one hall token serves every provider, and
        // expired there means no refresh token.
        let Some(provider) = manifest.providers().config_owners().next() else {
            continue;
        };
        let state = state_of(server, provider, &materialised);
        // With no declared login, only a stored token that went bad counts:
        // none at all may be all the server needs.
        let no_login = requirement == AuthRequirement::NotRequired;
        if state == CredentialState::Expired || (state == CredentialState::Missing && !no_login) {
            let or_key = if no_login {
                format!(" or `ivar mcp auth {} --token-stdin`", server.name)
            } else {
                String::new()
            };
            findings.push(Finding::new(
                "mcp.auth_missing",
                server.name.clone(),
                format!("`{}` is not authenticated in the hall", server.name),
                format!("Run `ivar mcp auth {}`{or_key}.", server.name),
            ));
        }
    }

    findings
}

/// Check the user-owned Codex configuration without changing it.
pub(super) fn diagnose_codex_trust(manifest: &Manifest, layout: &Layout) -> Vec<Finding> {
    if !manifest.providers().available().contains(&Provider::Codex) {
        return Vec::new();
    }
    let Some(home) = providers::codex_config_home() else {
        return vec![codex_trust_warning("Codex home is unknown")];
    };
    codex_home_findings(layout.root(), &home.join("config.toml"))
}

/// The project trust of one Codex home, then, once the hall is trusted there,
/// the guard hook's.
fn codex_home_findings(root: &Utf8Path, config: &Utf8Path) -> Vec<Finding> {
    let findings = codex_trust_at(root, config);
    if findings.is_empty() {
        codex_guard_at(root, config)
    } else {
        findings
    }
}

/// A warning when a Codex reading `config` would run without ivar's guard
/// hook. ivar's own launches check this anyway; a Codex started elsewhere (a
/// T3 Code child) does not, and Codex skips an untrusted hook without a word.
fn codex_guard_at(root: &Utf8Path, config: &Utf8Path) -> Vec<Finding> {
    let Err(failure) = providers::codex_guard_trust_at(root, config) else {
        return Vec::new();
    };
    let fix = failure.fix_actions.first().map_or_else(
        || format!("Open Codex with `CODEX_HOME` set to the folder of `{config}` and trust the hall's hooks."),
        |action| action.what.clone(),
    );
    vec![Finding::new(
        "codex.guard_untrusted",
        config.to_string(),
        format!(
            "a Codex started outside ivar with this config (a T3 Code child) runs without ivar's guard: {}",
            failure.what
        ),
        fix,
    )]
}

fn codex_trust_warning(reason: &str) -> Finding {
    Finding::new(
        "codex.trust_unverified",
        "codex",
        format!("could not verify Codex hall trust: {reason}"),
        "Check the Codex configuration, then run `ivar doctor` again.".to_owned(),
    )
}

fn codex_trust_at(root: &Utf8Path, path: &Utf8Path) -> Vec<Finding> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => {
            return vec![codex_trust_warning(&format!(
                "cannot read `{path}`: {error}"
            ))];
        }
    };
    let config = match text.parse::<toml_edit::DocumentMut>() {
        Ok(config) => config,
        Err(error) => {
            return vec![codex_trust_warning(&format!(
                "invalid TOML in `{path}`: {error}"
            ))];
        }
    };
    let roots = [Some(root.to_path_buf()), root.canonicalize_utf8().ok()];
    if roots.into_iter().flatten().any(|root| {
        config
            .get("projects")
            .and_then(|projects| projects.get(root.as_str()))
            .and_then(|project| project.get("trust_level"))
            .and_then(toml_edit::Item::as_str)
            == Some("trusted")
    }) {
        return Vec::new();
    }
    let key = toml_edit::Value::from(root.as_str()).to_string();
    vec![Finding::new(
        "codex.hall_untrusted",
        root.to_string(),
        "Codex does not trust the hall, so its MCP servers and guard and capture hooks do not load"
            .to_owned(),
        format!(
            "Set `trust_level = \"trusted\"` in `[projects.{key}]` in `{path}` (create the table if needed), then run `ivar doctor` to verify."
        ),
    )]
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/hall/doctor/harness.rs"]
mod tests;
