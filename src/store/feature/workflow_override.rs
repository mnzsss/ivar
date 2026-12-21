//! `features/<name>/execution/workflow-override.json`: the model override a
//! coordinator gave one run, kept so another coordinator that resumes the same
//! Run Receipt applies it again.
//!
//! It lives next to the receipt, in the part of the feature that travels
//! between machines, and names the run it belongs to: a new run, with a new
//! id, never inherits it. Local state through the versioned [`Store`] with
//! [`Policy::Local`], like the receipt itself.

use serde::{Deserialize, Serialize};

use crate::domain::feature::RunId;
use crate::domain::name::FeatureName;
use crate::domain::workflow::WorkflowPolicy;
use crate::error::Failure;
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::versioned::{Policy, Store};

/// The file's schema version. v1 has no predecessor.
const VERSION: u32 = 1;

/// An explicit workflow policy and the run it applies to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunOverride {
    /// Schema version, stamped by the store.
    pub version: u32,
    /// The run this override belongs to.
    pub run_id: RunId,
    /// The policy, shaped like `ivar.json`'s `workflow`.
    pub policy: WorkflowPolicy,
}

impl RunOverride {
    /// An override for `run_id`.
    #[must_use]
    pub const fn new(run_id: RunId, policy: WorkflowPolicy) -> Self {
        Self {
            version: VERSION,
            run_id,
            policy,
        }
    }

    /// Read the override of `feature`; `Ok(None)` when none was ever given.
    /// Whether it belongs to the current run is the caller's to check.
    ///
    /// # Errors
    ///
    /// [`Failure`] when the file exists but cannot be read, or is newer than
    /// this binary understands.
    pub fn read(layout: &Layout, feature: &FeatureName) -> Result<Option<Self>, Failure> {
        store(layout, feature).read().map_err(Failure::from)
    }

    /// Write it atomically, replacing any earlier run's override.
    ///
    /// # Errors
    ///
    /// [`Failure`] when the execution directory or the file cannot be written.
    pub fn write(&self, layout: &Layout, feature: &FeatureName) -> Result<(), Failure> {
        fs::ensure_dir(&layout.execution_dir(feature))?;
        store(layout, feature).write(self).map_err(Failure::from)
    }
}

fn store(layout: &Layout, feature: &FeatureName) -> Store<RunOverride> {
    Store::new(
        layout.workflow_override(feature),
        Vec::new(),
        VERSION,
        Policy::Local,
    )
}
