//! Whether OpenCode would load config from outside the hall root.
//!
//! OpenCode walks from its cwd up to the git root and, in every dir, loads
//! `opencode.json(c)` and each `.opencode/` dir with its `opencode.json(c)`,
//! plugins (executed code) and `package.json` (it runs `npm install`; opencode
//! 1.19.6). Those beyond the hall root run outside `ivar guard`.

use camino::Utf8Path;

use crate::domain::provider::Provider;
use crate::error::{Failure, FixAction};

/// Refuse an OpenCode launch in the hall at `hall_root`, from `cwd` (the view
/// dir, or the dir it will be made in), that would load a config layer
/// outside the guard.
///
/// # Errors
///
/// Returns [`Failure`] (`harness.opencode_stray_config_layer`) when an
/// OpenCode config file or dir sits in a dir between `cwd` and the hall root.
pub fn preflight(hall_root: &Utf8Path, cwd: &Utf8Path) -> Result<(), Failure> {
    let Some(stray) = crate::providers::layers::stray_layers(Provider::OpenCode, hall_root, cwd)
        .into_iter()
        .next()
    else {
        return Ok(());
    };
    Err(Failure::blocked(
        "harness.opencode_stray_config_layer",
        format!(
            "`{stray}` sits between the session and the hall root, so OpenCode would load it, outside the guard, over the hall's own config"
        ),
    )
    .expected("OpenCode config only at the hall root, written by `ivar sync`")
    .actual(format!("`{stray}`"))
    .fix(FixAction::safe(
        "harness.remove_opencode_config_layer",
        format!("Review and remove `{stray}`, then start the session again."),
    )))
}

#[cfg(test)]
#[path = "../../../tests/unit/providers/opencode/layers.rs"]
mod tests;
