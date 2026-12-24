//! Create, enable and disable a global skill.

use crate::domain::name::RepoName;
use crate::error::{Failure, FixAction, Outcome, Warning};
use crate::infra::{frontmatter, fs};

use crate::domain::skill::SkillFrontmatter;

use super::change::{Change, Done, GlobalChange};
use super::{Ctx, Global, not_found, refuse_hall_options};
use crate::action::skill::{create::CreateInput, remove::RemoveInput, toggle::ToggleInput};

/// Make a skill in the global repository and give it to the agents.
///
/// The skill is put together in `staging/` and moves into place with one
/// `rename`, so no agent sees half of it. The write lock and the check for the
/// name keep others out; a `rename` still replaces an empty folder that
/// appeared in between, which is the one case it does not refuse.
pub fn create(ctx: &Ctx, input: &CreateInput) -> Outcome<GlobalChange> {
    refuse_hall_options(&[("--hall", input.hall)])?;
    let id = RepoName::new(&input.id)?;
    let mut global = Global::write(ctx)?;
    // Refuses a `skills/` that is a link, before anything is written in it.
    global.skills()?;
    let dir = global.layout.skill(id.as_str());
    // The disk answers, not the list: a link, even a broken one, holds the name.
    if global.taken(id.as_str())? {
        return Err(Failure::blocked(
            "skill.already_exists",
            format!("global skill `{id}` already exists"),
        )
        .expected("a name no global skill has")
        .actual(format!("`{dir}` exists"))
        .fix(FixAction::safe(
            "skill.use_existing",
            "Edit the existing skill, or remove it deliberately first.",
        )));
    }
    let staged = fs::TempDir::new_in(&global.layout.staging())?;
    let header = SkillFrontmatter::authored(id.as_str(), input.description.clone());
    fs::write_text(
        &staged.path().join("SKILL.md"),
        &frontmatter::replace("\n", &header)?,
    )?;
    // What was chosen for an older skill of this name is not about this one.
    let before = global.config.clone();
    global.forget_disabled(&[id.as_str().to_owned()])?;
    if let Err(failure) = fs::rename(staged.path(), &dir) {
        // No skill was made, so the earlier choice for this name stays.
        let _ = global.configure(before);
        return Err(failure.into());
    }
    global.finish(
        Change::Created,
        Done {
            changed: vec![id.as_str().to_owned()],
            unchanged: Vec::new(),
            ..Done::default()
        },
    )
}

/// Give a skill back to the agents of this machine.
pub fn enable(ctx: &Ctx, input: &ToggleInput) -> Outcome<GlobalChange> {
    toggle(ctx, input, Change::Enabled)
}

/// Take a skill away from the agents of this machine, keeping its folder.
pub fn disable(ctx: &Ctx, input: &ToggleInput) -> Outcome<GlobalChange> {
    toggle(ctx, input, Change::Disabled)
}

pub fn remove(ctx: &Ctx, input: &RemoveInput) -> Outcome<GlobalChange> {
    let id = input.skill.as_str();
    let mut global = Global::write(ctx)?;
    let skills = global.skills()?;
    // Changes in a folder that cannot be read would not be seen below.
    let mut scan = global.scan(&skills)?;
    if let Some(failure) = scan.unread.remove(id) {
        return Err(failure);
    }
    let changed = scan.changed(&skills);
    if let Some(dir) = changed.get(id) {
        return Err(crate::error::Failure::blocked(
            "skill.global.changed",
            format!("global skill `{id}` was changed on this machine"),
        )
        .expected("the content as it was downloaded")
        .actual(format!("`{dir}` has changes"))
        .fix(
            crate::error::FixAction::safe(
                "skill.global.keep_changes",
                "Make the changes part of the global skills.",
            )
            .command(super::command("detach", id)),
        )
        .fix(crate::error::FixAction::unsafe_(
            "skill.global.drop_changes",
            format!("Delete `{dir}` to drop the changes, then run the command again."),
        )));
    }
    let present = skills.has(id);
    let residual = scan.versions.iter().any(|v| v.id == id)
        || global.config.disabled.contains(id)
        || global.has_global_agent_link(id)
        || global.removal_is_pending(id)?;
    if !present && !residual {
        return Err(super::not_found(id));
    }
    if present {
        crate::infra::fs::ensure_dir(&global.layout.staging())?;
        let staged = global.layout.staging().join(format!("removed-{id}"));
        // What is there is from a removal the person already asked for.
        crate::infra::fs::remove_path(&staged)?;
        crate::infra::fs::rename(&global.layout.skill(id), &staged)?;
    }
    global.forget_disabled(&[id.to_owned()])?;
    global.finish(
        Change::Removed,
        Done {
            changed: vec![id.to_owned()],
            ..Done::default()
        },
    )
}

fn toggle(ctx: &Ctx, input: &ToggleInput, change: Change) -> Outcome<GlobalChange> {
    let enable = change == Change::Enabled;
    let mut global = Global::write(ctx)?;
    // The text is only compared, never made a path.
    let id = input.skill.as_str();
    let skills = global.skills()?;
    let scan = global.scan(&skills)?;
    let changed = scan.changed(&skills);
    // Without this, enabling a skill no agent can get would look like success.
    let warnings = skills
        .skills
        .iter()
        .filter(|skill| enable && skill.id.as_str() == id)
        // The links say why a folder of `downloads/` cannot be read.
        .filter(|skill| !changed.contains_key(id) && !scan.unread.contains_key(skill.id.as_str()))
        .filter_map(|skill| scan.missing(skill, &changed))
        .map(Warning::from)
        .collect();
    let mut config = global.config.clone();
    // The choice can outlive the folder, and then it can still be undone.
    if !skills.has(id)
        && !changed.contains_key(id)
        && !scan.unread.contains_key(id)
        && !(enable && config.disabled.contains(id))
    {
        return Err(not_found(id));
    }
    let changed = if enable {
        config.disabled.remove(id)
    } else {
        config.disabled.insert(id.to_owned())
    };
    global.configure(config)?;
    let ids = vec![id.to_owned()];
    let done = if changed {
        Done {
            changed: ids,
            warnings,
            ..Done::default()
        }
    } else {
        Done {
            unchanged: ids,
            warnings,
            ..Done::default()
        }
    };
    global.finish(change, done)
}

impl Global {
    /// Whether an interrupted removal of `id` left its folder in `staging/`.
    fn removal_is_pending(&self, id: &str) -> Result<bool, Failure> {
        let staging = self.layout.staging();
        if !fs::is_real_dir(&staging)? {
            return Ok(false);
        }
        let staged = format!("removed-{id}");
        Ok(fs::read_dir(&staging)?
            .iter()
            .any(|entry| entry.file_name() == Some(staged.as_str())))
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/global/manage.rs"]
mod tests;
