//! `.ivar/local.json` — a user's own layer over the hall's context profiles.
//!
//! Optional and gitignored with the rest of `.ivar/`. It may define profiles
//! the hall does not and narrow the hall's, never widen them (see
//! [`crate::domain::context::profile`]), and it may pick its own default
//! profile. Unlike `ivar.json` it is not versioned for migration: it holds one
//! person's choices, and a `version` is only there to refuse a file a newer
//! `ivar` wrote.
//!
//! ```json
//! { "version": 1, "context": { "default_profile": "lean", "profiles": { "lean": { "skills": { "deny": ["big"] } } } } }
//! ```

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::domain::context::profile::{Layer, ProfileDef};
use crate::error::{Failure, FixAction};
use crate::infra::json;
use crate::store::layout::Layout;

/// The version this build reads.
const VERSION: u32 = 1;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Overlay {
    #[serde(default)]
    version: Option<u32>,
    #[serde(default)]
    context: Option<Context>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Context {
    #[serde(default)]
    default_profile: Option<String>,
    #[serde(default)]
    profiles: BTreeMap<String, ProfileDef>,
}

/// The local layer of context profiles. Absent file, empty layer.
///
/// # Errors
///
/// A blocked [`Failure`] when the file is not valid JSON, has a key this build
/// does not know, or was written by a newer `ivar`.
pub fn read(layout: &Layout) -> Result<Layer, Failure> {
    let path = layout.local_overlay();
    let Some(raw) = json::read::<serde_json::Value>(&path)? else {
        return Ok(Layer::default());
    };
    let invalid = |reason: String| {
        Failure::blocked(
            "context.local_overlay_invalid",
            format!("`{path}` cannot be used: {reason}"),
        )
        .expected("a JSON object with `version` 1 and an optional `context`")
        .actual(reason)
        .fix(FixAction::safe(
            "context.fix_local_overlay",
            format!("Fix `{path}`, or delete it to use the hall's profiles as they are."),
        ))
    };
    let overlay: Overlay = serde_json::from_value(raw).map_err(|e| invalid(e.to_string()))?;
    if let Some(version) = overlay.version
        && version != VERSION
    {
        return Err(invalid(format!(
            "version {version}; this build reads version {VERSION}"
        )));
    }
    let context = overlay.context.unwrap_or_default();
    Ok(Layer {
        profiles: context.profiles,
        default: context.default_profile,
    })
}

#[cfg(test)]
#[path = "../../tests/unit/store/local_overlay.rs"]
mod tests;
