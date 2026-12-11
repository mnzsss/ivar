//! `ivar context profile`: the profile a session here would use, and where
//! each setting of it comes from. Also the one resolution `session start` and
//! `session reconnect` go through, so what is shown is what is applied.

use std::collections::BTreeMap;
use std::io;

use serde::Serialize;

use crate::action::{Ctx, discover_hall, read_manifest};
use crate::domain::context::SourceClass;
use crate::domain::context::profile::{
    self, Deferral, Layers, Problem, Resolved, Selection, SettingView, World, check_known,
};
use crate::domain::provider::Provider;
use crate::domain::skill::SkillRoot;
use crate::error::{Failure, FixAction, Outcome, Report, WriteHuman};
use crate::store::layout::Layout;
use crate::store::local_overlay;
use crate::store::manifest::Manifest;

use super::inspect::{DEFAULT_MODEL, InspectInput, inventory};

#[derive(Debug, Clone, Default)]
pub struct ProfileInput {
    /// The profile to resolve instead of the default.
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProfileReport {
    pub schema: &'static str,
    pub profile: String,
    /// What chose it: `explicit`, `local`, `hall` or `implicit`.
    pub chosen_by: profile::Choice,
    /// The hash a session snapshot records.
    pub hash: String,
    pub settings: Vec<SettingView>,
}

pub fn run(ctx: &Ctx, input: &ProfileInput) -> Outcome<ProfileReport> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;
    let resolved = resolve(ctx, &layout, &manifest, input.profile.as_deref())?;
    Ok(Report::new(ProfileReport {
        schema: "ivar.context.profile/1",
        profile: resolved.name.clone(),
        chosen_by: resolved.chosen_by,
        hash: resolved.hash.clone(),
        settings: resolved.settings(),
    }))
}

impl WriteHuman for ProfileReport {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(
            w,
            "Profile `{}` (chosen by {:?})",
            self.profile, self.chosen_by
        )?;
        writeln!(w, "Hash {}", self.hash)?;
        if self.settings.is_empty() {
            return writeln!(w, "Nothing is restricted.");
        }
        for s in &self.settings {
            writeln!(w, "  {:<16} {}  [{}]", s.key, s.value, s.origin)?;
        }
        Ok(())
    }
}

/// Resolve the effective profile for a session in this hall and check every
/// name it cites, so a mistake stops the session before it starts.
///
/// `explicit` is `--profile`; the hall and local layers decide the rest.
///
/// # Errors
///
/// A blocked [`Failure`] naming every problem found.
pub(crate) fn resolve(
    ctx: &Ctx,
    layout: &Layout,
    manifest: &Manifest,
    explicit: Option<&str>,
) -> Result<Resolved, Failure> {
    let layers = Layers {
        hall: manifest.context_profiles(),
        local: local_overlay::read(layout)?,
    };
    let resolved = profile::resolve(&layers, explicit).map_err(|problems| blocked(&problems))?;
    if resolved.is_unrestricted() {
        return Ok(resolved);
    }
    let problems = check_known(&resolved, &world(ctx, layout, manifest, &resolved)?);
    if problems.is_empty() {
        Ok(resolved)
    } else {
        Err(blocked(&problems))
    }
}

/// The profile `name` (`None` for the implicit `all`) as this hall resolves
/// it, for what a session materialises.
///
/// Resolution only: the names a profile cites are checked when a session
/// starts, and a session re-materialised later must not stop for them.
///
/// # Errors
///
/// A blocked [`Failure`] when the layers do not resolve.
pub(crate) fn resolved_for_view(
    layout: &Layout,
    manifest: &Manifest,
    name: Option<&str>,
) -> Result<Resolved, Failure> {
    let Some(name) = name else {
        return Ok(Resolved::implicit(profile::Choice::Implicit));
    };
    let layers = Layers {
        hall: manifest.context_profiles(),
        local: local_overlay::read(layout)?,
    };
    profile::resolve(&layers, Some(name)).map_err(|problems| blocked(&problems))
}

/// Refuse, before a Claude Code session starts or reconnects, a profile that
/// gives one of the hall's MCP servers an `allow` list.
///
/// Claude Code has no allow-only mechanism that also excludes tools a server
/// adds later, and ivar does not enumerate third-party tools, so a deny list
/// built from a catalog snapshot would leave later additions available
/// ([ADR 0016, D1](../../../docs/adr/0016-context-selection-through-native-harness-mechanisms.md)).
/// The error names the server. Codex, which has `enabled_tools`, is not
/// refused.
///
/// # Errors
///
/// A blocked [`Failure`] naming the first affected server.
pub(crate) fn ensure_filters_supported(
    resolved: &Resolved,
    provider: Provider,
) -> Result<(), Failure> {
    if provider != Provider::ClaudeCode {
        return Ok(());
    }
    let Some((server, _)) = resolved
        .mcp
        .iter()
        .find(|(_, tracked)| matches!(tracked.value, Selection::Allow(_)))
    else {
        return Ok(());
    };
    Err(Failure::blocked(
        "profile.mcp_allow_unsupported",
        format!(
            "profile `{}` gives the MCP server `{server}` an `allow` list, which Claude Code cannot apply",
            resolved.name
        ),
    )
    .expected("a `deny` list for the server: Claude Code has no allow-only filter that also excludes tools added later")
    .actual(format!("`mcp.{server}.allow` in profile `{}`", resolved.name))
    .fix(FixAction::safe(
        "context.use_deny_for_claude",
        format!(
            "Name the tools to hide in `mcp.{server}.deny`, or start this profile under Codex. Hiding a tool is not a permission: the guard still decides what runs."
        ),
    )))
}

/// Every decision to defer an instruction in any layer of this hall, whatever
/// profile holds it, so the one who opens a stub can tell it was a decision.
///
/// # Errors
///
/// A blocked [`Failure`] when the local layer cannot be read.
pub(crate) fn recorded_deferrals(
    layout: &Layout,
    manifest: &Manifest,
) -> Result<Vec<Deferral>, Failure> {
    let layers = Layers {
        hall: manifest.context_profiles(),
        local: local_overlay::read(layout)?,
    };
    Ok(layers
        .hall
        .profiles
        .values()
        .chain(layers.local.profiles.values())
        .flat_map(|def| def.on_demand.iter().flatten().cloned())
        .collect())
}

/// What the hall has, as far as `resolved` asks about it. The inventory is only
/// walked when the profile names sources.
fn world(
    ctx: &Ctx,
    layout: &Layout,
    manifest: &Manifest,
    resolved: &Resolved,
) -> Result<World, Failure> {
    let mut world = World {
        servers: manifest
            .mcp_servers()
            .iter()
            .map(|s| s.name.clone())
            .collect(),
        ..World::default()
    };
    if resolved.skills.is_some() {
        for (dir, root) in [
            (layout.hall_skills(), SkillRoot::Hall),
            (layout.hall_skills_local(), SkillRoot::Local),
        ] {
            let skills = crate::action::skill::enumerate::enumerate(&dir, root)?;
            world
                .skills
                .extend(skills.into_iter().map(|s| s.id.as_str().to_owned()));
        }
    }
    if resolved.sources.is_some() || !resolved.on_demand.is_empty() {
        let input = InspectInput {
            hall_only: true,
            ..InspectInput::default()
        };
        let records = inventory(ctx, layout, &input, DEFAULT_MODEL)?;
        // A file holds policy whatever is denied unless every region of it is
        // policy, so a file is protected only when all its records are. Among
        // the rest the lowest class wins, so the answer never depends on the
        // order of the records.
        let mut classes: BTreeMap<String, SourceClass> = BTreeMap::new();
        let mut regions: BTreeMap<String, SourceClass> = BTreeMap::new();
        for record in records {
            let id = record
                .id
                .split_once("#L")
                .map_or(record.id.as_str(), |(file, _)| file)
                .to_owned();
            let class = SourceClass::ALL
                .iter()
                .copied()
                .find(|c| c.as_str() == record.class)
                .ok_or_else(|| {
                    Failure::failed(
                        "context.unknown_source_class",
                        format!(
                            "source `{}` has the unknown class `{}`",
                            record.id, record.class
                        ),
                    )
                })?;
            regions.insert(record.id.clone(), class);
            classes
                .entry(id)
                .and_modify(|seen| {
                    *seen = match (seen.is_protected(), class.is_protected()) {
                        (true, _) => class,
                        (false, true) => *seen,
                        (false, false) => (*seen).min(class),
                    };
                })
                .or_insert(class);
        }
        world.sources = classes;
        world.regions = regions;
    }
    Ok(world)
}

fn blocked(problems: &[Problem]) -> Failure {
    let what = problems
        .iter()
        .map(|p| format!("{}: {}", p.subject, p.message))
        .collect::<Vec<_>>()
        .join("; ");
    let code = problems
        .first()
        .map_or("context.profile_invalid", |p| p.code);
    let codes: Vec<&str> = problems.iter().map(|p| p.code).collect();
    Failure::blocked(code, what)
        .expected("a context profile that exists and cites only what the hall has")
        .actual(format!("{} problem(s): {}", problems.len(), codes.join(", ")))
        .fix(FixAction::safe(
            "context.fix_profile",
            "Fix the profile in `ivar.json` or `.ivar/local.json`, or choose another with `--profile`. `ivar context profile` shows what resolves.",
        ))
        .details(serde_json::json!({
            "problems": problems.iter().map(|p| serde_json::json!({
                "code": p.code, "subject": p.subject, "message": p.message,
            })).collect::<Vec<_>>(),
        }))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/context/profile.rs"]
mod tests;
