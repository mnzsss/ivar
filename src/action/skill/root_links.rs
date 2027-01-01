//! What is at a hall-root skill link's path, and whether ivar may touch it.
//!
//! `ivar skill sync` acts on the answer and `ivar skill doctor` reports it, so
//! both read it from here.

use std::time::UNIX_EPOCH;

use camino::Utf8Path;

use crate::domain::provider::Provider;
use crate::domain::skill::{RenderMode, Skill, SkillRoot};
use crate::domain::skill_sync::{Action, MaterialStatus, State, Step, Target, TargetId};
use crate::error::Warning;
use crate::harness::skills::HallEntries;
use crate::infra::{fs, hash};
use crate::store::layout::Layout;
use crate::store::{render, skill};

use super::sync::update_state_entry;

/// The providers whose root skill dir `skills.expose_at_root` fills: the
/// available ones that read skills at the hall root. OpenCode and Omp follow
/// the rules without the option.
pub(crate) fn exposed_targets(available: &[TargetId]) -> Vec<TargetId> {
    available
        .iter()
        .copied()
        .filter(|target| matches!(target, TargetId::Claude | TargetId::Codex))
        .collect()
}

/// The enabled skills `skills.expose_at_root` links: the hall-wide ones. A
/// skill scoped to repos by `repos:` has no scope at the root, so it stays in
/// the view dirs of the sessions that carry those repos.
pub(crate) fn exposed_skills(skills: Vec<Skill>) -> Vec<Skill> {
    skills
        .into_iter()
        .filter(|skill| !skill.is_repo_scoped())
        .collect()
}

/// What is at a root link's path, as far as ivar may touch it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RootLink {
    /// Nothing is there.
    Missing,
    /// It is the link ivar made, or one equivalent to it.
    Linked,
    /// The skill is already there, and ivar did not record it as linked: a
    /// symlink reaches it, or the root's skill dir is a link to ivar's own, so
    /// what is there is the skill itself.
    Adoptable,
    /// A recorded link whose destination is gone.
    Broken,
    /// The copy an earlier ivar made, still the same as the skill.
    Copied,
    /// The copy an earlier ivar made, no longer the same as the skill: the
    /// skill was updated since, or somebody edited the copy.
    OldCopy,
    /// Something ivar did not create, or no longer owns.
    Conflict,
}

/// Classify the path of `skill`'s link at one root target. `recorded` is how
/// ivar recorded what it made there, if it did.
pub(crate) fn classify_root_link(
    path: &Utf8Path,
    skill: &Skill,
    recorded: Option<RenderMode>,
) -> RootLink {
    let Ok(found) = fs::read_symlink(path) else {
        return RootLink::Conflict;
    };
    match found {
        fs::SymlinkTarget::Absent => RootLink::Missing,
        fs::SymlinkTarget::NotASymlink if is_the_skill(path, &skill.dir) => match recorded {
            Some(RenderMode::Symlink) => RootLink::Linked,
            _ => RootLink::Adoptable,
        },
        fs::SymlinkTarget::NotASymlink => match recorded {
            Some(RenderMode::Copy) if same_contents(path, &skill.dir) => RootLink::Copied,
            Some(RenderMode::Copy) => RootLink::OldCopy,
            _ => RootLink::Conflict,
        },
        fs::SymlinkTarget::Target(_) => {
            if same_dir(path, &skill.dir) {
                if recorded.is_some() {
                    RootLink::Linked
                } else {
                    RootLink::Adoptable
                }
            } else if recorded.is_some() && !fs::exists(path).unwrap_or(true) {
                RootLink::Broken
            } else {
                RootLink::Conflict
            }
        }
    }
}

fn same_contents(a: &Utf8Path, b: &Utf8Path) -> bool {
    matches!((hash::contents(a), hash::contents(b)), (Ok(a), Ok(b)) if a == b)
}

/// How `state` records what ivar made for the skill `id` at `target`.
pub(crate) fn recorded(state: &State, id: &str, target: TargetId) -> Option<RenderMode> {
    let provider = state.installations.get(id)?.providers.get(&target)?;
    Some(provider.mode.unwrap_or_default())
}

/// The entries of `provider`'s root skill dir that are hall skills, by
/// directory name, so the shipped-skill reconciliation leaves them alone even
/// when they are named `ivar-*`. A link to a hall skill counts whether or not
/// ivar recorded it: one made by hand is not ivar's to delete. Reads the state files on every call, and an
/// unreadable one counts as empty.
pub(crate) fn hall_entries(layout: &Layout, provider: Provider) -> HallEntries {
    let Ok(entries) = fs::read_dir(&layout.skills_dir(&provider)) else {
        return HallEntries::default();
    };
    let roots = [
        (SkillRoot::Hall, layout.hall_skills()),
        (SkillRoot::Local, layout.hall_skills_local()),
    ]
    .map(|(root, dir)| {
        let state = skill::read(layout.root(), root)
            .unwrap_or_default()
            .unwrap_or_default();
        (state, dir)
    });
    let target = TargetId::from(provider);
    let mut hall = HallEntries::default();
    for path in &entries {
        let Some(name) = path.file_name() else {
            continue;
        };
        // With the skill dir itself linked into `.ivar/`, the entry is the
        // skill's own folder.
        if roots
            .iter()
            .any(|(_, dir)| is_the_skill(path, &dir.join(name)))
        {
            hall.own.insert(name.to_owned());
            hall.links.insert(name.to_owned());
            continue;
        }
        let is_link = matches!(fs::read_symlink(path), Ok(fs::SymlinkTarget::Target(_)));
        let hall_link = roots.iter().any(|(state, dir)| {
            let here = dir.join(name);
            if is_link && same_dir(path, &here) {
                return true;
            }
            let Some(mode) = recorded(state, name, target) else {
                return false;
            };
            // `state.json` is committed and `source_path` is absolute, so in
            // another clone it names somebody else's machine: the skill's
            // folder in this clone counts too.
            state
                .installations
                .get(name)
                .is_some_and(|entry| is_ours(path, &entry.source_path, mode))
                || is_ours(path, &here, mode)
        });
        if hall_link {
            hall.links.insert(name.to_owned());
        }
    }
    hall
}

/// Whether `a` and `b` resolve to the same directory, whatever the spelling of
/// the link (relative, absolute, through a symlinked parent).
fn same_dir(a: &Utf8Path, b: &Utf8Path) -> bool {
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// Whether `path` is the skill `source` itself and not something made for it:
/// with the links among its parents followed, it is the skill's place in ivar's
/// folder, or the folder a link in that place leads to.
fn is_the_skill(path: &Utf8Path, source: &Utf8Path) -> bool {
    let place = |path: &Utf8Path| {
        let parent = fs::canonicalize(path.parent()?).ok()?;
        Some(parent.join(path.file_name()?))
    };
    let at = place(path);
    at.is_some() && (at == place(source) || at == fs::canonicalize(source).ok())
}

/// Whether what is at `path` is still what ivar made for `source`: absent,
/// a dangling link, a link that reaches `source` (however it is spelled), or
/// for a copy a real directory. Never `source` itself.
pub(crate) fn is_ours(path: &Utf8Path, source: &Utf8Path, mode: RenderMode) -> bool {
    if is_the_skill(path, source) {
        return false;
    }
    matches!(
        render::verify_status(path, source, mode),
        MaterialStatus::Ok | MaterialStatus::Missing
    ) || (mode == RenderMode::Symlink
        && matches!(fs::read_symlink(path), Ok(fs::SymlinkTarget::Target(_)))
        && same_dir(path, source))
}

/// The planner targets of every exposed skill at every root target, with the
/// paths ivar must not touch left out (`skill.sync.root_conflict`). A link
/// that already reaches the skill and that ivar did not record is adopted:
/// only its record is written, into `state`. Whether any was.
pub(super) fn build_root_targets(
    layout: &Layout,
    skills: &[Skill],
    exposed: &[TargetId],
    state: &mut State,
    may_adopt: bool,
    warnings: &mut Vec<Warning>,
) -> (Vec<Target>, bool) {
    let mut targets = Vec::new();
    let mut adopted = false;
    for skill in skills {
        for &target_id in exposed {
            let relative = skill::target_path(target_id, skill.id.as_str());
            let path = layout.root().join(&relative);
            let recorded = recorded(state, skill.id.as_str(), target_id);
            let status = match classify_root_link(&path, skill, recorded) {
                RootLink::Missing => MaterialStatus::Missing,
                RootLink::Linked => MaterialStatus::Ok,
                RootLink::Broken => MaterialStatus::BrokenSymlink,
                RootLink::Copied => MaterialStatus::NotLink,
                RootLink::OldCopy => {
                    warnings.push(Warning::new(
                        "skill.sync.root_copy_outdated",
                        format!("{}@{}", skill.id, target_id.as_str()),
                        old_copy_message(&path, skill),
                    ));
                    continue;
                }
                RootLink::Adoptable if !may_adopt => continue,
                RootLink::Adoptable => {
                    let step = Step {
                        skill: skill.id.clone(),
                        target_id,
                        target: path,
                        source: skill.dir.clone(),
                        action: Action::Create,
                        mode: RenderMode::Symlink,
                        reason: Some("adopt existing target".to_owned()),
                    };
                    update_state_entry(state, &step, &compute_source_hash(&skill.dir));
                    adopted = true;
                    continue;
                }
                RootLink::Conflict => {
                    warnings.push(Warning::new(
                        "skill.sync.root_conflict",
                        format!("{}@{}", skill.id, target_id.as_str()),
                        format!(
                            "`{path}` exists and ivar did not create it, so `{}` is not linked there; move it away and run `ivar skill sync`",
                            skill.id
                        ),
                    ));
                    continue;
                }
            };
            targets.push(Target {
                id: target_id,
                skill: skill.id.clone(),
                path,
                source_path: skill.dir.clone(),
                source_hash: compute_source_hash(&skill.dir),
                status,
            });
        }
    }
    (targets, adopted)
}

/// What to do about a [`RootLink::OldCopy`]: `sync` and `doctor` both say it.
pub(crate) fn old_copy_message(path: &Utf8Path, skill: &Skill) -> String {
    format!(
        "`{path}` is a copy an earlier ivar made and it is not the same as the skill `{}` any more, so an agent at the hall root reads the old text; it may hold an edit of yours, so it stays until you delete it and run `ivar skill sync`",
        skill.id
    )
}

fn compute_source_hash(dir: &Utf8Path) -> String {
    let mtime = fs::stat(dir)
        .ok()
        .flatten()
        .and_then(|meta| meta.modified().ok())
        .map_or(0, |time| {
            time.duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        });
    format!("mtime:{mtime}")
}

#[cfg(test)]
#[path = "../../../tests/unit/action/skill/root_links.rs"]
mod tests;
