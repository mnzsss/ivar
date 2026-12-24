//! Create, enable and disable a global skill.

use crate::domain::name::RepoName;
use crate::error::{Failure, FixAction, Outcome};
use crate::infra::{frontmatter, fs};

use crate::domain::skill::SkillFrontmatter;

use super::change::{Change, Done, GlobalChange};
use super::{Ctx, Global, not_found, refuse_hall_options};
use crate::action::skill::{create::CreateInput, toggle::ToggleInput};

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
    global.skills()?;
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

fn toggle(ctx: &Ctx, input: &ToggleInput, change: Change) -> Outcome<GlobalChange> {
    let enable = change == Change::Enabled;
    let mut global = Global::write(ctx)?;
    // The text is only compared, never made a path.
    let id = input.skill.as_str();
    global.skills()?;
    let mut config = global.config.clone();
    // The choice can outlive the folder, and then it can still be undone.
    if !global.taken(id)? && !(enable && config.disabled.contains(id)) {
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
            unchanged: Vec::new(),
        }
    } else {
        Done {
            changed: Vec::new(),
            unchanged: ids,
        }
    };
    global.finish(change, done)
}

#[cfg(test)]
#[path = "../../../tests/unit/action/global/manage.rs"]
mod tests;
