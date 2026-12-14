use std::io;

use camino::Utf8PathBuf;
use serde::Serialize;

use crate::action::{Ctx, discover_hall};
use crate::domain::feature::RunReceipt;
use crate::domain::name::FeatureName;
use crate::domain::session::rfc3339_now;
use crate::error::{Outcome, Report, WriteHuman};
use crate::store::feature::run;

use crate::action::plan::identity::PlanIdentity;

#[derive(Debug, Clone)]
pub struct AcceptRevisionInput {
    pub feature: String,
    pub plan: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
pub struct AcceptRevisionOutcome {
    pub feature: FeatureName,
    pub receipt: RunReceipt,
    pub receipt_path: Utf8PathBuf,
}
impl WriteHuman for AcceptRevisionOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(w, "Run {} now awaits resume", self.receipt.id)
    }
}

pub fn accept_revision(ctx: &Ctx, input: AcceptRevisionInput) -> Outcome<AcceptRevisionOutcome> {
    let layout = discover_hall(ctx)?;
    let feature = FeatureName::new(input.feature)?;
    let plan = super::plan_path(ctx, &layout, &feature, input.plan.as_deref());
    super::import_legacy(&layout, &feature, plan.clone())?;

    let _run_lock = super::lock_run(&layout, &feature)?;
    let identity = PlanIdentity::require(&plan)?;
    super::require_plan_approval(&layout, &feature, &identity)?;
    let mut receipt =
        RunReceipt::read(&layout, &feature)?.ok_or_else(|| super::run_missing(&feature))?;
    let (session_id, provider) = super::resolve_coordinator(&layout, &feature, &receipt)?;
    receipt.accept_revision(identity.fingerprint, session_id, provider, rfc3339_now())?;
    receipt.plan_path = plan;
    receipt.write(&layout)?;
    // The revision may bring new packets or includes; `true` keeps what the
    // earlier agents received.
    let warnings = super::start::save_task_snapshots(ctx, &layout, &receipt, true);
    Ok(Report::with_warnings(
        AcceptRevisionOutcome {
            receipt_path: run::current_path(&layout, &feature),
            feature,
            receipt,
        },
        warnings,
    ))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/execute/accept_revision.rs"]
mod tests;
