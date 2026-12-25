//! `ivar skill list` — the skills the hall can use, from both roots.

use std::io;

use camino::Utf8PathBuf;
use serde::Serialize;

use crate::domain::name::RepoName;
use crate::domain::skill::SkillRoot;
use crate::error::{Outcome, Report, Warning, WriteHuman};
use crate::infra::frontmatter;
use crate::infra::fs;
use crate::store::skill;

use super::super::discover_hall;
use crate::action::Ctx;

/// One skill's summary.
#[derive(Debug, Clone, Serialize)]
pub struct SkillSummary {
    /// The skill's id — its folder name under its root.
    pub id: RepoName,
    /// The skill's description, from its `SKILL.md` frontmatter.
    pub description: String,
    /// Which root defines it — the committed hall directory, or the personal
    /// one that never enters git.
    pub root: SkillRoot,
    /// `false` when `ivar skill disable` turned it off.
    pub enabled: bool,
}

/// What `ivar skill list` found.
#[derive(Debug, Clone, Serialize)]
pub struct ListOutcome {
    /// The hall root this ran against.
    pub root: Utf8PathBuf,
    /// One entry per skill, sorted by id.
    pub skills: Vec<SkillSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub global: Option<crate::action::global::GlobalView>,
}

impl WriteHuman for ListOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        if self.skills.is_empty() && self.global.as_ref().is_none_or(|g| g.skills.is_empty()) {
            writeln!(w, "No skills in {}.", self.root)?;
            return Ok(());
        }
        writeln!(
            w,
            "Skills in {}{}:",
            self.root,
            if self.global.as_ref().is_some_and(|g| !g.skills.is_empty()) {
                " and global skills"
            } else {
                ""
            }
        )?;
        let mut table = crate::infra::table::new(&["SKILL", "DESCRIPTION", "ORIGIN"]);
        let mut rows = self
            .skills
            .iter()
            .map(|skill| {
                (
                    skill.id.as_str(),
                    skill.description.as_str(),
                    match (skill.root, skill.enabled) {
                        (SkillRoot::Hall, true) => "hall",
                        (SkillRoot::Hall, false) => "hall (disabled)",
                        (SkillRoot::Local, true) => "local",
                        (SkillRoot::Local, false) => "local (disabled)",
                    },
                )
            })
            .collect::<Vec<_>>();
        if let Some(global) = &self.global {
            rows.extend(global.skills.iter().map(|item| {
                (
                    item.id.as_str(),
                    item.description.as_str(),
                    if item.enabled {
                        "global"
                    } else {
                        "global (disabled)"
                    },
                )
            }));
        }
        rows.sort_by(|a, b| a.0.cmp(b.0));
        for (id, description, origin) in rows {
            table.add_row(vec![id, description, origin]);
        }
        crate::infra::table::write(w, &table)
    }
}
/// List the skills in both roots.
///
/// A skill whose `SKILL.md` is unreadable or has no parseable frontmatter is
/// listed with an empty description rather than failing the whole listing —
/// a status command does not hide seven skills because one is malformed.
/// (`doctor` is where the malformation gets named.)
///
/// This is why `list` scans directories itself instead of calling
/// [`enumerate`](super::enumerate::enumerate): the shared enumerator drops a
/// skill it cannot parse, which is right for `sync` (an unparseable skill
/// cannot be materialised) and wrong here (the user asked what is on disk).
/// A colliding id is therefore *shown twice*, once per root, rather than
/// hidden — `sync` is where the refusal belongs.
pub fn list(ctx: &Ctx) -> Outcome<ListOutcome> {
    let layout = discover_hall(ctx)?;
    let disabled = skill::read_disabled(layout.root())?;
    let mut skills = Vec::new();

    for (dir, root) in [
        (layout.hall_skills(), SkillRoot::Hall),
        (layout.hall_skills_local(), SkillRoot::Local),
    ] {
        if !fs::is_dir(&dir)? {
            continue;
        }
        for entry in fs::read_dir(&dir)? {
            if !fs::is_dir(&entry)? {
                continue;
            }
            let Some(name) = entry.file_name() else {
                continue;
            };
            let Ok(id) = RepoName::new(name) else {
                continue;
            };
            skills.push(SkillSummary {
                description: read_description(&dir.join(name)),
                enabled: !disabled.disabled.contains(id.as_str()),
                id,
                root,
            });
        }
    }

    skills.sort_by(|a, b| a.id.cmp(&b.id));

    let names = skills
        .iter()
        .filter(|s| s.enabled)
        .map(|s| s.id.as_str())
        .collect::<Vec<_>>();
    let mut warnings = Vec::<Warning>::new();
    let global = crate::action::global::view_beside_hall(ctx, names, &mut warnings);
    Ok(Report::with_warnings(
        ListOutcome {
            root: layout.root().to_path_buf(),
            skills,
            global,
        },
        warnings,
    ))
}

/// The `description` from a skill's `SKILL.md` frontmatter, or an empty
/// string when it cannot be read.
fn read_description(skill_dir: &camino::Utf8Path) -> String {
    let skill_path = skill_dir.join("SKILL.md");
    let Ok(Some(source)) = fs::read_text(&skill_path) else {
        return String::new();
    };
    frontmatter::parse_at::<SkillMeta>(&skill_path, &source)
        .map(|meta| meta.description)
        .unwrap_or_default()
}

/// The frontmatter shape every `SKILL.md` carries.
#[derive(Debug, serde::Deserialize)]
struct SkillMeta {
    description: String,
}

#[cfg(test)]
#[path = "../../../tests/unit/action/skill/list.rs"]
mod tests;
