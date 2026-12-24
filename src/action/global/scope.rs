use crate::action::{Ctx, discover_hall};
use crate::error::{Failure, FixAction};
use crate::store::layout::Layout;

use super::Global;

/// Whether a read-only skill command should show the global skills.
pub fn shows_global(ctx: &Ctx, asked: bool) -> bool {
    asked || (ctx.home().is_some() && matches!(Layout::discover(&ctx.cwd), Ok(None)))
}

/// Find the hall a mutating skill command will change.
pub fn hall_to_change(ctx: &Ctx, verb: &str) -> Result<Layout, Failure> {
    discover_hall(ctx).map_err(|failure| {
        if failure.code == "hall.not_found" && ctx.home().is_some() {
            let what = "Or add `--global` to the command, to change your global skills instead.";
            let action = if verb == "remove" {
                FixAction::unsafe_("skill.use_global", what)
            } else {
                FixAction::safe("skill.use_global", what)
            };
            failure.fix(action)
        } else {
            failure
        }
    })
}

/// A global command that can handle this name, if the global state is readable.
pub fn global_command(ctx: &Ctx, verb: &str, id: &str) -> Option<String> {
    let global = Global::read(ctx).ok()?;
    let skills = global.skills().ok()?;
    let exists = skills.get(id).is_some();
    let changed = matches!(verb, "detach" | "enable" | "disable")
        && (global
            .changed()
            .is_ok_and(|changed| changed.contains_key(id))
            || global.unread().is_ok_and(|unread| unread.contains_key(id)));
    (exists || changed).then(|| super::command(verb, id))
}

pub(crate) fn global_fix(verb: &str, command: String) -> FixAction {
    let what = "Use `-g` to change the global skill.";
    let action = if verb == "remove" {
        FixAction::unsafe_("skill.use_global", what)
    } else {
        FixAction::safe("skill.use_global", what)
    };
    action.command(command)
}

#[cfg(test)]
#[path = "../../../tests/unit/action/global/scope.rs"]
mod tests;
