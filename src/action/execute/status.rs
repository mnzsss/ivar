use std::io;

use serde::Serialize;

use crate::action::{Ctx, discover_hall};
use crate::domain::feature::{CheckpointKind, RunId, RunReceipt};
use crate::domain::name::FeatureName;
use crate::error::{Failure, Outcome, Report, WriteHuman};
use crate::store::feature::run;

#[derive(Debug, Clone)]
pub struct StatusInput {
    pub feature: String,
    pub plan: Option<String>,
    pub history: bool,
    pub run: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
pub struct StatusOutcome {
    pub receipts: Vec<RunReceipt>,
    /// Whether the current receipt's plan and packets still match its pin.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_matches: Option<bool>,
}
impl WriteHuman for StatusOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        for receipt in &self.receipts {
            writeln!(w, "Run {}: {}", receipt.id, receipt.status)?;
            writeln!(
                w,
                "  plan: {} ({})",
                receipt.plan_path, receipt.plan_fingerprint
            )?;
            if self.plan_matches == Some(false) && receipt.holds_lock() {
                writeln!(
                    w,
                    "  the plan or its task packets changed since this run was authorised"
                )?;
            }
            writeln!(w, "  provenance: {}", receipt.provenance)?;
            writeln!(w, "  mode: {}", receipt.mode)?;
            for wave in receipt.checkpoints.iter().filter_map(|c| c.wave.as_ref()) {
                writeln!(w, "  wave {}: {}", wave.number, wave.summary)?;
            }
            for summary in receipt
                .checkpoints
                .iter()
                .filter(|c| c.kind == CheckpointKind::Paused)
                .filter_map(|c| c.summary.as_deref())
            {
                writeln!(w, "  paused: {summary}")?;
            }
            writeln!(
                w,
                "  recovery: {}",
                match receipt.status {
                    crate::domain::feature::RunStatus::Blocked =>
                        "resume with `execute start --resume`",
                    crate::domain::feature::RunStatus::Diverged => {
                        "accept the approved plan with `execute accept-revision`"
                    }
                    _ => "none",
                }
            )?;
            let evidence =
                receipt
                    .final_diff
                    .as_ref()
                    .map_or("no final filesystem evidence", |diff| {
                        if diff.is_empty() {
                            "final filesystem evidence: no changes"
                        } else {
                            "final filesystem evidence: changes recorded"
                        }
                    });
            writeln!(w, "  evidence: {evidence}")?;
        }
        Ok(())
    }
}

pub fn status(ctx: &Ctx, input: StatusInput) -> Outcome<StatusOutcome> {
    let layout = discover_hall(ctx)?;
    let feature = FeatureName::new(input.feature)?;
    super::import_legacy(
        &layout,
        &feature,
        super::plan_path(ctx, &layout, &feature, input.plan.as_deref()),
    )?;
    let asked_for_one_run = input.run.is_some();
    let receipts = if let Some(id) = input.run {
        RunReceipt::find(&layout, &feature, &RunId::new(id)?)?
            .into_iter()
            .collect()
    } else if input.history {
        run::history(&layout, &feature)?
    } else {
        run::history(&layout, &feature)?
            .into_iter()
            .take(1)
            .collect()
    };
    if receipts.is_empty() {
        let missing = Failure::blocked("execute.run_missing", "no matching run receipt exists");
        return Err(if asked_for_one_run {
            missing
        } else {
            missing.fix(super::start_run_fix(&feature))
        });
    }
    let plan_matches = if let Some(receipt) =
        receipts.first().filter(|receipt| receipt.holds_lock())
    {
        let plan =
            crate::action::plan::identity::PlanIdentity::read(&ctx.resolve(&receipt.plan_path))?;
        Some(plan.is_some_and(|plan| plan.matches(&receipt.plan_fingerprint)))
    } else {
        None
    };
    Ok(Report::new(StatusOutcome {
        receipts,
        plan_matches,
    }))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/execute/status.rs"]
mod tests;
