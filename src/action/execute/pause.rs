//! `ivar feature execute pause`: stop an active run mid-wave, record where
//! it stopped, and push the feature so the run resumes here or on another
//! machine.

use std::io;

use camino::Utf8PathBuf;
use serde::Serialize;

use crate::action::{Ctx, discover_hall};
use crate::domain::feature::RunReceipt;
use crate::domain::name::FeatureName;
use crate::domain::session::rfc3339_now;
use crate::error::{Outcome, Report, WriteHuman};
use crate::store::feature::run;

/// What `ivar feature execute pause` needs.
#[derive(Debug, Clone)]
pub struct PauseInput {
    /// The feature's name, unvalidated.
    pub feature: String,
    /// Done tasks, pending tasks, and the next step.
    pub summary: String,
}

/// What `ivar feature execute pause` recorded.
#[derive(Debug, Clone, Serialize)]
pub struct PauseOutcome {
    /// The feature.
    pub feature: FeatureName,
    /// The receipt, now `blocked` with a `paused` checkpoint last.
    pub receipt: RunReceipt,
    /// Where the receipt was written.
    pub receipt_path: Utf8PathBuf,
}

impl WriteHuman for PauseOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(w, "Run {} paused", self.receipt.id)?;
        writeln!(
            w,
            "Resume with `ivar feature execute start {0} --resume`, here or on another \
             machine after `ivar feature pull {0}`.",
            self.feature
        )
    }
}

/// Pause the active run of `input.feature`, then push the feature.
///
/// # Errors
///
/// Refuses with `execute.run_missing` when the feature has no run, and with
/// `execute.run_wrong_state` / `execute.run_terminal` when the run is not
/// active. A push that cannot happen is a warning, never an error.
pub fn pause(ctx: &Ctx, input: PauseInput) -> Outcome<PauseOutcome> {
    // Deliberately no T3 thread check (ADR-0022): pausing is how a person takes
    // over the run of a thread that died.
    let layout = discover_hall(ctx)?;
    let feature = FeatureName::new(input.feature)?;
    let run_lock = super::lock_run(&layout, &feature)?;
    let mut receipt =
        RunReceipt::read(&layout, &feature)?.ok_or_else(|| super::run_missing(&feature))?;
    let (session, provider) = super::resolve_coordinator(&layout, &feature, &receipt)?;
    receipt.pause(session, provider, input.summary, rfc3339_now())?;
    receipt.write(&layout)?;
    drop(run_lock);
    let warnings = super::sync_run(&layout, &feature);
    Ok(Report::with_warnings(
        PauseOutcome {
            receipt_path: run::current_path(&layout, &feature),
            feature,
            receipt,
        },
        warnings,
    ))
}
