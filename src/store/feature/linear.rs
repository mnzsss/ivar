//! `features/<name>/planning/linear.json`: the Linear issue a feature is
//! planned from. A feature with no such file is planned on disk.
//!
//! It is a file of its own because a field in `feature.json` would raise that
//! file's version, and an older ivar would then refuse every feature, the ones
//! planned on disk included. It travels in the feature's snapshot.

use serde::{Deserialize, Serialize};

use crate::domain::linear::{is_address, is_identifier};
use crate::domain::name::FeatureName;
use crate::error::{Failure, FixAction};
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::versioned::{Policy, Store};

/// The file's schema version. v1 has no predecessor.
const VERSION: u32 = 1;

/// The issue of a feature, and what ivar needs to copy it again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinearLink {
    /// Schema version, stamped by the store.
    pub version: u32,
    /// The issue's identifier, such as `ABC-123`.
    pub issue: String,
    /// The issue's address, for people.
    pub url: String,
    /// The short path: `plan.md` alone, with no `requirements.md` to copy.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub short: bool,
    /// The id of the document that holds the analysis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analysis: Option<String>,
    /// Every time a person chose to go on without comparing with Linear.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<SkippedCheck>,
}

/// One comparison a person chose to skip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedCheck {
    pub at: String,
    /// The command that went on, such as `plan approve`.
    pub command: String,
    pub reason: String,
    /// The code of the failure that kept ivar from reading Linear.
    pub cause: String,
}

impl LinearLink {
    #[must_use]
    pub const fn new(issue: String, url: String, short: bool) -> Self {
        Self {
            version: VERSION,
            issue,
            url,
            short,
            analysis: None,
            skipped: Vec::new(),
        }
    }

    /// The link of `feature`; `Ok(None)` for a feature planned on disk.
    ///
    /// # Errors
    ///
    /// [`Failure`] when the file exists but cannot be read, is newer than this
    /// binary understands, or has a field that does not stay on its line.
    pub fn read(layout: &Layout, feature: &FeatureName) -> Result<Option<Self>, Failure> {
        let link: Option<Self> = store(layout, feature).read()?;
        if let Some(link) = &link {
            link.require_valid(layout, feature)?;
        }
        Ok(link)
    }

    /// Write it atomically.
    ///
    /// # Errors
    ///
    /// [`Failure`] when a field does not stay on its line, and when the planning
    /// directory or the file cannot be written.
    pub fn write(&self, layout: &Layout, feature: &FeatureName) -> Result<(), Failure> {
        self.require_valid(layout, feature)?;
        fs::ensure_dir(&layout.planning_dir(feature))?;
        store(layout, feature).write(self).map_err(Failure::from)
    }

    /// The file travels between machines, and its fields are printed where one
    /// line is expected. The refusal never repeats the value.
    fn require_valid(&self, layout: &Layout, feature: &FeatureName) -> Result<(), Failure> {
        let (field, expected) = if !is_identifier(&self.issue) {
            ("issue", "an identifier such as `ABC-123`")
        } else if !is_address(&self.url) {
            ("url", "an address with no space and no control character")
        } else {
            return Ok(());
        };
        let refresh = format!("`ivar plan refresh {feature}`");
        // The short path has no copy to write the link again from.
        let way_out = if self.short {
            format!("Correct `{field}` in the file, then run {refresh}.")
        } else {
            format!(
                "Delete the file, then run {refresh}: it writes the link again from the copy, without the analysis document and the skipped checks."
            )
        };
        Err(Failure::blocked(
            "linear.link_invalid",
            format!(
                "`{field}` in `{}` is not valid",
                layout.linear_link(feature)
            ),
        )
        .expected(expected)
        .fix(FixAction::unsafe_("linear.repair_link", way_out)))
    }
}

fn store(layout: &Layout, feature: &FeatureName) -> Store<LinearLink> {
    Store::new(
        layout.linear_link(feature),
        Vec::new(),
        VERSION,
        Policy::Local,
    )
}

#[cfg(test)]
#[path = "../../../tests/unit/store/feature/linear.rs"]
mod tests;
