//! Per-profile native agents in a session's view dir.
//!
//! Every profile of the hall except the implicit `all` becomes the agent
//! `ivar-<profile>`: `.claude/agents/ivar-<profile>.md` for Claude Code and
//! `.codex/agents/ivar-<profile>.toml` for Codex. An agent runs with the
//! intersection of its profile and the session's, so it only narrows
//! ([ADR 0016, D7](../../../docs/adr/0016-context-selection-through-native-harness-mechanisms.md#d7--native-agents)).
//!
//! Written when the view dir is materialised, before the harness launches.
//! ivar owns only the `ivar-*` files that carry its marker: the user's agents
//! are never touched, and an agent whose profile is gone is removed. A harness
//! with no agent files (T3, OpenCode, OMP) gets none and is told so: isolation
//! is never faked. What a format cannot express is reported per agent as
//! `context.agent_partial`.
//!
//! Never fails the session: any problem becomes a warning. Hidden is not
//! blocked: the guard still decides what an agent may run.

use camino::{Utf8Path, Utf8PathBuf};

use crate::domain::context::agent::{self, Agent};
use crate::domain::context::profile::{self, Layers};
use crate::domain::provider::Provider;
use crate::domain::skill::SkillRoot;
use crate::error::{Failure, Warning};
use crate::harness::config::agent as files;
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::local_overlay;
use crate::store::manifest::Manifest;

use super::view::MaterialiseReport;

/// Where Claude Code reads project agents, relative to the view dir.
const CLAUDE_AGENTS: &str = ".claude/agents";
/// Where Codex reads project agents, relative to the view dir.
const CODEX_AGENTS: &str = ".codex/agents";

/// Write the agents of this hall into `view_dir` for `provider`, under the
/// session profile `session` (`None` is the implicit `all`).
pub(super) fn materialise(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    view_dir: &Utf8Path,
    session: Option<&str>,
    report: &mut MaterialiseReport,
    codex_trust: impl FnOnce(&Layout) -> Result<(), Failure>,
) {
    let layers = match local_overlay::read(layout) {
        Ok(local) => Layers {
            hall: manifest.context_profiles(),
            local,
        },
        Err(failure) => {
            warn(
                report,
                "context.agent_unavailable",
                view_dir.as_str(),
                format!("no agent was written or removed: {}", failure.what),
            );
            return;
        }
    };
    let names = layers.names();
    match provider {
        Provider::ClaudeCode | Provider::Codex => {}
        Provider::T3 | Provider::OpenCode | Provider::Omp => {
            if !names.is_empty() {
                warn(
                    report,
                    "context.agent_unsupported",
                    provider.id(),
                    format!(
                        "{} has no verified native agent files, so the {} profile(s) are not offered as agents and nothing is isolated",
                        provider.id(),
                        names.len()
                    ),
                );
            }
            return;
        }
    }

    let session =
        match crate::action::context::profile::resolved_for_view(layout, manifest, session) {
            Ok(resolved) => resolved,
            Err(failure) => {
                warn(
                    report,
                    "context.agent_unavailable",
                    view_dir.as_str(),
                    format!("no agent was written or removed: {}", failure.what),
                );
                return;
            }
        };
    let Some(profiles) = resolve_all(&layers, &names, report) else {
        return;
    };

    let hall_text = hall_instructions(layout);
    let agents: Vec<Agent> = profiles
        .iter()
        .map(|p| {
            agent::build(
                p,
                &session,
                manifest.mcp_servers(),
                manifest.name(),
                &hall_text,
            )
        })
        .collect();

    let mut desired = Vec::new();
    for agent in &agents {
        let (content, gaps) = render(layout, provider, view_dir, agent, report);
        for reason in gaps {
            warn(
                report,
                "context.agent_partial",
                &agent.name,
                format!("`{}` only partly applies: {reason}", agent.name),
            );
        }
        desired.push((agent.name.clone(), content));
    }

    write_files(layout, provider, view_dir, desired, report, codex_trust);
}

/// Sync `desired` into the harness's agent dir and report what that found.
fn write_files(
    layout: &Layout,
    provider: Provider,
    view_dir: &Utf8Path,
    mut desired: Vec<(String, String)>,
    report: &mut MaterialiseReport,
    codex_trust: impl FnOnce(&Layout) -> Result<(), Failure>,
) {
    let outcome = match provider {
        Provider::ClaudeCode => {
            files::sync(&view_dir.join(CLAUDE_AGENTS), "md", &desired).map_err(|e| e.to_string())
        }
        _ => {
            if !desired.is_empty()
                && let Err(failure) = codex_trust(layout)
            {
                warn(
                    report,
                    "context.agent_not_applied",
                    view_dir.as_str(),
                    format!(
                        "Codex loads project config only from a trusted project, so the profile agents are not written: {}",
                        failure.what
                    ),
                );
                desired.clear();
            }
            sync_codex(provider, view_dir, &desired, report)
        }
    };
    match outcome {
        Ok(synced) => {
            for name in synced.conflicts {
                warn(
                    report,
                    "context.agent_conflict",
                    &name,
                    format!(
                        "`{name}` is an agent file ivar did not write, so it was kept and the profile's agent is not offered"
                    ),
                );
            }
        }
        Err(error) => warn(
            report,
            "context.agent_unwritten",
            view_dir.as_str(),
            format!("the profile agents were not written: {error}"),
        ),
    }
}

/// Every named profile resolved, or `None` after a warning: a layer that does
/// not resolve says nothing about which agents should stay, so none is
/// written or removed.
fn resolve_all(
    layers: &Layers,
    names: &[String],
    report: &mut MaterialiseReport,
) -> Option<Vec<profile::Resolved>> {
    let mut profiles = Vec::new();
    for name in names {
        match profile::resolve(layers, Some(name)) {
            Ok(resolved) => profiles.push(resolved),
            Err(problems) => {
                let what = problems
                    .iter()
                    .map(|p| format!("{}: {}", p.subject, p.message))
                    .collect::<Vec<_>>()
                    .join("; ");
                warn(
                    report,
                    "context.agent_unavailable",
                    name,
                    format!("no agent was written or removed: {what}"),
                );
                return None;
            }
        }
    }
    Some(profiles)
}

fn warn(report: &mut MaterialiseReport, code: &'static str, subject: &str, what: String) {
    report.warnings.push(Warning::new(code, subject, what));
}

/// The agent file for `provider`, and what it cannot express.
fn render(
    layout: &Layout,
    provider: Provider,
    view_dir: &Utf8Path,
    agent: &Agent,
    report: &mut MaterialiseReport,
) -> (String, Vec<String>) {
    let mut gaps: Vec<String> = agent.unexpressed.clone();
    match provider {
        Provider::ClaudeCode => {
            let (content, allow_only) = files::claude(agent);
            for server in allow_only {
                gaps.push(format!(
                    "Claude Code has no allow-only filter that also excludes tools added later, so `{server}`'s allow list is not applied"
                ));
            }
            if agent.skills.is_some() {
                gaps.push(
                    "Claude Code agents cannot hide skills (their `skills` field preloads them), so every skill the session has stays visible"
                        .to_owned(),
                );
            }
            (content, gaps)
        }
        _ => {
            let hidden = hidden_skills(layout, provider, view_dir, agent, report);
            (files::codex(agent, &hidden), gaps)
        }
    }
}

/// The `SKILL.md` of each hall skill the agent does not see, as linked into
/// the view dir.
fn hidden_skills(
    layout: &Layout,
    provider: Provider,
    view_dir: &Utf8Path,
    agent: &Agent,
    report: &mut MaterialiseReport,
) -> Vec<Utf8PathBuf> {
    let Some(selection) = &agent.skills else {
        return Vec::new();
    };
    let mut hidden = Vec::new();
    for (dir, root) in [
        (layout.hall_skills(), SkillRoot::Hall),
        (layout.hall_skills_local(), SkillRoot::Local),
    ] {
        match crate::action::skill::enumerate::enumerate(&dir, root) {
            Ok(skills) => hidden.extend(
                skills
                    .into_iter()
                    .filter(|s| !selection.admits(s.id.as_str()))
                    .map(|s| {
                        view_dir
                            .join(provider.skills_dir())
                            .join(s.id.as_str())
                            .join("SKILL.md")
                    }),
            ),
            Err(failure) => warn(
                report,
                "context.agent_partial",
                &agent.name,
                format!("its skills were not filtered: {}", failure.what),
            ),
        }
    }
    hidden.sort();
    hidden.dedup();
    hidden
}

/// Sync the Codex agents into the view's read-only `.codex` dir: lift the
/// guard, write, put it back. The agents dir is guarded the same way. The lift
/// is a [`fs::LiftedGuard`], so the guard returns on every path out.
fn sync_codex(
    provider: Provider,
    view_dir: &Utf8Path,
    desired: &[(String, String)],
    report: &mut MaterialiseReport,
) -> Result<files::Synced, String> {
    let config_dir = view_dir.join(provider.config_dir());
    let agents_dir = view_dir.join(CODEX_AGENTS);
    let agents_exist = fs::is_dir(&agents_dir).unwrap_or(true);
    if desired.is_empty() && !agents_exist {
        return Ok(files::Synced::default());
    }
    let _guard = fs::LiftedGuard::lift(&[&config_dir, &agents_dir]).map_err(|f| f.what)?;
    let result = files::sync(&agents_dir, "toml", desired).map_err(|e| e.to_string());
    // A dir the sync just created was never guarded; guard it like the rest.
    if let Err(error) = fs::clear_write_bits(&agents_dir) {
        warn(
            report,
            "context.agent_unguarded",
            agents_dir.as_str(),
            format!("the view's Codex dir could not be made read-only again: {error}"),
        );
    }
    result
}

/// The canonical `HALL.md` as the session instructions read it: empty when it
/// is missing or not a regular file.
fn hall_instructions(layout: &Layout) -> String {
    let canonical = layout.hall_instructions();
    match fs::read_symlink(&canonical) {
        Ok(fs::SymlinkTarget::NotASymlink) => {
            fs::read_text(&canonical).ok().flatten().unwrap_or_default()
        }
        _ => String::new(),
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/session/agents.rs"]
mod tests;
