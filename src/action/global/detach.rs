//! Detach a downloaded global skill without changing its contents.

use camino::Utf8Path;

use crate::action::skill::detach::DetachInput;
use crate::domain::skill::{SkillFrontmatter, Source};
use crate::error::{Failure, FixAction, Outcome};
use crate::infra::{frontmatter, fs, hash};

use super::change::{Change, Done, GlobalChange};
use super::{Global, not_found};

pub fn detach(ctx: &super::Ctx, input: &DetachInput) -> Outcome<GlobalChange> {
    let global = Global::write(ctx)?;
    let skills = global.skills()?;
    let id = &input.skill;
    let changed = global.changed()?;
    if let (Some(content), Some(authored)) = (changed.get(id), skills.get(id))
        && matches!(authored.source, Source::Authored)
    {
        if interrupted(&global, id, content, authored.description.as_deref())? {
            if let Some(version) = global
                .versions()?
                .into_iter()
                .find(|version| version.id == *id && version.dir == *content)
            {
                global.discard(id, &version.commit)?;
            }
            return global.finish(
                Change::Detached,
                Done {
                    changed: vec![id.clone()],
                    ..Done::default()
                },
            );
        }
        return Err(already_exists(id, &global.layout.skill(id), content));
    }
    let Some(pointer) = skills.get(id) else {
        if let Some((_, reason)) = skills.unreadable.iter().find(|(name, _)| name == id) {
            return Err(unreadable(id, reason, &global.layout.skill(id)));
        }
        if changed.contains_key(id) && global.taken(id)? {
            return Err(already_exists(
                id,
                &global.layout.skill(id),
                changed.get(id).unwrap_or(&global.layout.skill(id)),
            ));
        }
        if changed.contains_key(id) {
            let content = changed.get(id).ok_or_else(|| not_downloaded(id))?;
            if global.taken(id)? {
                return Err(already_exists(id, &global.layout.skill(id), content));
            }
            return detach_orphan(global, id, content);
        }
        return Err(not_found(id));
    };
    let Source::External(source) = &pointer.source else {
        if changed.contains_key(id) {
            return Err(already_exists(
                id,
                &global.layout.skill(id),
                changed.get(id).unwrap_or(&global.layout.skill(id)),
            ));
        }
        return global.finish(
            Change::Detached,
            Done {
                unchanged: vec![id.clone()],
                ..Done::default()
            },
        );
    };
    let versions = global.versions()?;
    let pinned = versions.iter().find(|version| {
        source
            .sha
            .as_ref()
            .is_some_and(|sha| version.commit == *sha)
            && version.id == *id
            && version.path.as_deref() == Some(source.path.as_str())
    });
    // `changed` is keyed by skill id, so it remains the user's intended
    // content even after sync repins or removes the repository pointer.
    let edited = changed.get(id);
    let found = edited
        .cloned()
        .or_else(|| pinned.map(|version| version.dir.clone()));
    let Some(content) = found else {
        return Err(missing_content(&global, id)?);
    };
    let chosen_commit = versions
        .iter()
        .find(|version| version.dir == content)
        .map(|version| version.commit.clone());
    let Some(raw) = fs::read_text(&content.join("SKILL.md"))? else {
        return Err(Failure::blocked("skill.missing_file", format!("`{content}` has no SKILL.md, so it is not a skill any more"))
            .fix(FixAction::unsafe_("skill.global.drop_changes", format!("Write it again, or delete `{content}` to drop the changes and run `ivar skill sync -g`."))));
    };
    let header = detached_header(&raw, id, pointer.description.as_deref())?;
    install_copy(&global, id, &content, &header, edited.is_some())?;
    if let Some(commit) = chosen_commit {
        global.discard(id, &commit)?;
    }
    global.finish(
        Change::Detached,
        Done {
            changed: vec![id.clone()],
            ..Done::default()
        },
    )
}

fn interrupted(
    global: &Global,
    id: &str,
    content: &Utf8Path,
    description: Option<&str>,
) -> Result<bool, Failure> {
    if fs::links_stay_inside(&global.layout.skill(id)).is_err() {
        return Ok(false);
    }
    let staged = fs::TempDir::new_in(&global.layout.staging())?;
    let expected = staged.path().join("expected");
    fs::copy_dir_within(content, &expected, content)?;
    let Some(raw) = fs::read_text(&expected.join("SKILL.md"))? else {
        return Ok(false);
    };
    fs::write_text(
        &expected.join("SKILL.md"),
        &detached_header(&raw, id, description)?,
    )?;
    Ok(
        matches!((hash::contents(&expected), hash::contents(&global.layout.skill(id))), (Ok(left), Ok(right)) if left == right),
    )
}

fn install_copy(
    global: &Global,
    id: &str,
    content: &Utf8Path,
    header: &str,
    edited: bool,
) -> Result<(), Failure> {
    let target = global.layout.skill(id);
    let staged = fs::TempDir::new_in(&global.layout.staging())?;
    let copy = staged.path().join("skill");
    fs::copy_dir_within(content, &copy, content)?;
    fs::write_text(&copy.join("SKILL.md"), header)?;
    match fs::read_symlink(&target)? {
        fs::SymlinkTarget::Target(_) => Err(already_exists(id, &target, content)),
        fs::SymlinkTarget::NotASymlink if !fs::is_real_dir(&target)? => {
            Err(already_exists(id, &target, content))
        }
        fs::SymlinkTarget::NotASymlink => replace_pointer(&copy, &target, id, content),
        fs::SymlinkTarget::Absent if edited => {
            fs::rename(&copy, &target)?;
            Ok(())
        }
        fs::SymlinkTarget::Absent => Err(not_found(id)),
    }
}

fn replace_pointer(
    copy: &Utf8Path,
    target: &Utf8Path,
    id: &str,
    content: &Utf8Path,
) -> Result<(), Failure> {
    let entries = fs::read_dir(target)?;
    let mut obstacles = entries
        .into_iter()
        .filter(|entry| {
            entry
                .file_name()
                .is_some_and(|name| !crate::infra::hash::LEFT_BY_PROGRAMS.contains(&name))
        })
        .collect::<Vec<_>>();
    obstacles.sort();
    let pointer_file = target.join("SKILL.md");
    let text = fs::read_text(&pointer_file)?.unwrap_or_default();
    if !frontmatter::split(&text)?.body.trim().is_empty() {
        return Err(body_exists(&pointer_file, content));
    }
    if let Some(obstacle) = obstacles.into_iter().find(|path| *path != pointer_file) {
        return Err(already_exists(id, &obstacle, content));
    }
    fs::swap_into_place(copy, target)?;
    Ok(())
}

fn detached_header(raw: &str, id: &str, description: Option<&str>) -> Result<String, Failure> {
    let repaired = frontmatter::repaired(raw);
    frontmatter::split(&repaired).map_err(Failure::from)?;
    let without_source = frontmatter::remove_key(&repaired, "source").ok();
    let variants = [
        without_source.clone(),
        without_source
            .as_deref()
            .and_then(|text| with_name(text, id, description).ok()),
    ];
    for text in variants.into_iter().flatten() {
        if matches!(crate::store::skill::parse_frontmatter(&text), Ok(Some(header)) if header.name == id)
        {
            return Ok(text);
        }
    }
    frontmatter::replace(
        &repaired,
        &SkillFrontmatter {
            name: id.to_owned(),
            description: description.map(str::to_owned),
            source: None,
            repos: Vec::new(),
        },
    )
    .map_err(Failure::from)
}

fn detach_orphan(global: Global, id: &str, content: &Utf8Path) -> Outcome<GlobalChange> {
    let Some(raw) = fs::read_text(&content.join("SKILL.md"))? else {
        return Err(Failure::blocked("skill.missing_file", format!("`{content}` has no SKILL.md, so it is not a skill any more"))
            .fix(FixAction::unsafe_("skill.global.drop_changes", format!("Write it again, or delete `{content}` to drop the changes and run `ivar skill sync -g`."))));
    };
    let description = crate::store::skill::parse_frontmatter(&raw)
        .ok()
        .flatten()
        .and_then(|frontmatter| frontmatter.description);
    let header = detached_header(&raw, id, description.as_deref())?;
    let staged = fs::TempDir::new_in(&global.layout.staging())?;
    let copy = staged.path().join("skill");
    fs::copy_dir_within(content, &copy, content)?;
    fs::write_text(&copy.join("SKILL.md"), &header)?;
    fs::rename(&copy, &global.layout.skill(id))?;
    if let Some(version) = global
        .versions()?
        .into_iter()
        .find(|version| version.id == id && version.dir == content)
    {
        global.discard(id, &version.commit)?;
    }
    global.finish(
        Change::Detached,
        Done {
            changed: vec![id.to_owned()],
            ..Done::default()
        },
    )
}

fn with_name(raw: &str, id: &str, description: Option<&str>) -> Result<String, Failure> {
    let text = frontmatter::set_key(raw, "name", &id).map_err(Failure::from)?;
    if description.is_some()
        && crate::store::skill::parse_frontmatter(&text)
            .ok()
            .flatten()
            .is_some_and(|header| header.description.is_none())
    {
        return frontmatter::set_key(&text, "description", &description.unwrap_or_default())
            .map_err(Failure::from);
    }
    Ok(text)
}

/// Why `id` has no content to detach. `versions` passes over a folder it
/// cannot list, so for this skill, which needs it, the disk is asked again.
fn missing_content(global: &Global, id: &str) -> Result<Failure, Failure> {
    let folder = global.layout.downloads(id);
    if fs::read_symlink(&folder)? != fs::SymlinkTarget::Absent {
        fs::read_dir(&folder)?;
    }
    Ok(not_downloaded(id))
}

fn not_downloaded(id: &str) -> Failure {
    Failure::blocked(
        "skill.global.not_downloaded",
        format!("the content of global skill `{id}` is not on this machine"),
    )
    .expected("the version the global repository asks for")
    .fix(
        FixAction::safe(
            "skill.global.download",
            "Download it, then run the command again.",
        )
        .command("ivar skill sync -g"),
    )
}

fn unreadable(id: &str, reason: &str, dir: &Utf8Path) -> Failure {
    Failure::blocked(
        "skill.parse_error",
        format!("global skill `{id}` cannot be used: {reason}"),
    )
    .fix(FixAction::unsafe_(
        "skill.global.fix_folder",
        format!("Fix or remove `{dir}`, then run the command again."),
    ))
}

fn already_exists(id: &str, obstacle: &Utf8Path, content: &Utf8Path) -> Failure {
    let _ = id;
    Failure::blocked(
        "skill.already_exists",
        format!("`{obstacle}` is not a pointer to GitHub, so it was not replaced"),
    )
    .expected("nothing there but a pointer to GitHub")
    .actual(format!("`{content}` has the content to put there"))
    .fix(FixAction::unsafe_(
        "skill.global.make_room",
        format!("Move `{obstacle}` somewhere else, then run the command again."),
    ))
}

fn body_exists(obstacle: &Utf8Path, content: &Utf8Path) -> Failure {
    Failure::blocked(
        "skill.already_exists",
        format!("`{obstacle}` is not a pointer to GitHub, so it was not replaced"),
    )
    .expected("nothing there but a pointer to GitHub")
    .actual(format!("`{content}` has the content to put there"))
    .fix(FixAction::unsafe_(
        "skill.global.make_room",
        "Move the text under its header somewhere else, then run the command again.",
    ))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/global/detach.rs"]
mod tests;
