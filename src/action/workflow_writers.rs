//! `ivar workflow writers` — the writer reservations a feature still holds.
//!
//! A coordinator that resumes a run lists these before it dispatches, so a
//! writer its predecessor left running is reconciled instead of launched twice.
//! Reading only: nothing in the routing state changes.

use std::io;

use serde::Serialize;

use crate::domain::name::FeatureName;
use crate::error::{Failure, FixAction, Outcome as Done, Report, WriteHuman};
use crate::store::workflow_state::{self as state, OpenWriter};

use super::{Ctx, discover_hall};

const WRITERS_SCHEMA: &str = "ivar.workflow.writers/1";

/// Input for `ivar workflow writers`.
#[derive(Debug, Clone)]
pub struct WritersInput {
    /// The feature whose reservations to list.
    pub feature: String,
}

/// The open writer reservations of one feature.
#[derive(Debug, Clone, Serialize)]
pub struct WritersOutcome {
    schema: &'static str,
    feature: String,
    writers: Vec<OpenWriter>,
}

impl WriteHuman for WritersOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        if self.writers.is_empty() {
            return writeln!(w, "{}: no open writer reservations", self.feature);
        }
        for writer in &self.writers {
            writeln!(
                w,
                "{}: {} held by run {} (attempt {}, {}/{} on {})",
                self.feature,
                writer.task,
                writer.run_id,
                writer.attempt_token,
                writer.provider,
                writer.model,
                writer.instance
            )?;
        }
        Ok(())
    }
}

/// List the writers `feature` holds that were never reported.
pub fn writers(ctx: &Ctx, input: &WritersInput) -> Done<WritersOutcome> {
    let layout = discover_hall(ctx)?;
    FeatureName::new(input.feature.as_str()).map_err(|e| {
        Failure::blocked(
            "workflow.invalid_request",
            "the feature is not a feature name",
        )
        .expected("a feature name, as `ivar feature list` shows it")
        .actual(e.to_string())
        .fix(FixAction::safe(
            "workflow.fix_request",
            "Pass the feature the run executes.",
        ))
    })?;
    let writers = state::read(&layout, |st| st.open_writers(&input.feature))?;
    Ok(Report::new(WritersOutcome {
        schema: WRITERS_SCHEMA,
        feature: input.feature.clone(),
        writers,
    }))
}
