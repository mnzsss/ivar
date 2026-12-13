//! The cache of `ivar doctor --semantic`: `.ivar/context/semantic-cache.json`.
//!
//! Hall-local and gitignored by `.ivar/*`. It holds codes, source ids,
//! severities and confidences, never text, so deleting it loses nothing but
//! the saved agent run.

use crate::domain::context::semantic::Cache;
use crate::error::Failure;
use crate::infra::{fs, json};
use crate::store::layout::Layout;

/// The cache, or `None` when there is none or it does not parse: a damaged
/// cache is a miss, never an error.
#[must_use]
pub fn read(layout: &Layout) -> Option<Cache> {
    json::read::<Cache>(&layout.context_semantic_cache())
        .ok()
        .flatten()
}

/// Write the cache.
///
/// # Errors
///
/// When the file cannot be written.
pub fn write(layout: &Layout, cache: &Cache) -> Result<(), Failure> {
    json::write_canonical(&layout.context_semantic_cache(), cache)?;
    Ok(())
}

/// Delete the cache. Returns whether there was one.
///
/// # Errors
///
/// When the file cannot be removed.
pub fn forget(layout: &Layout) -> Result<bool, Failure> {
    let path = layout.context_semantic_cache();
    let existed = fs::exists(&path)?;
    fs::remove_file(&path)?;
    if let Some(parent) = path.parent() {
        let _ = fs::remove_empty_dir(parent);
    }
    Ok(existed)
}
