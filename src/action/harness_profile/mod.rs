//! Edit the portable harness profile independently of its native installation,
//! and preview what installing it would change.

use camino::{Utf8Path, Utf8PathBuf};

use crate::action::Ctx;
use crate::error::Failure;
use crate::store::layout::GlobalLayout;

mod apply;
mod import;

pub use apply::{ProfileReceipt, apply};
pub(in crate::action) use import::recovery;
mod preview;

pub(crate) use import::{Include, Input as ImportInput, recover, run as import};
pub use preview::{
    ManagedElement, PlannedTarget, ProfileOperation, ProfilePlan, TargetValue, preview_revision,
};
pub(crate) use preview::{show_preview, show_rollback};

fn home(ctx: &Ctx) -> Result<Utf8PathBuf, Failure> {
    let home = ctx
        .home()
        .ok_or_else(|| Failure::blocked("profile.no_home", "cannot resolve the user's home"))?;
    Ok(crate::infra::fs::canonicalize(home)?)
}

/// Whether `path` is the link ivar made to the global instructions. The
/// profile neither writes through it nor reads it as the person's own file.
fn links_global_instructions(layout: &GlobalLayout, path: &Utf8Path) -> bool {
    matches!(
        crate::infra::fs::read_symlink(path),
        Ok(crate::infra::fs::SymlinkTarget::Target(target)) if target == layout.instructions()
    )
}

/// The folder a harness reads its own settings from, native override included.
fn configured_root(ctx: &Ctx, home: &Utf8Path, env: &str, default: &str) -> Utf8PathBuf {
    match std::env::var(env) {
        Ok(root) if !root.is_empty() => ctx.cwd.join(root),
        _ => home.join(default),
    }
}
