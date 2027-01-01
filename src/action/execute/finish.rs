use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use crate::action::{Ctx, discover_hall};
use crate::domain::feature::{CoordinatorReport, RunOutcome, RunReceipt};
use crate::domain::name::FeatureName;
use crate::domain::session::rfc3339_now;
use crate::error::{Failure, FixAction, Outcome, Report, WriteHuman};
use crate::infra::fs;
use crate::store::feature::run;

use super::snapshot;
use crate::action::plan::identity::PlanIdentity;

#[derive(Debug, Clone)]
pub struct FinishInput {
    pub feature: String,
    pub plan: Option<String>,
    pub report_json: String,
    pub outcome: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct FinishOutcome {
    pub feature: FeatureName,
    pub receipt: RunReceipt,
    pub receipt_path: Utf8PathBuf,
}
impl WriteHuman for FinishOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(w, "Run {} is {}", self.receipt.id, self.receipt.status)
    }
}

/// The contract a coordinator report must satisfy, printed by `--print-schema`.
#[derive(Debug, Clone, Serialize)]
pub struct ReportSchema {
    pub report: schemars::Schema,
    pub outcomes: Vec<String>,
}

impl ReportSchema {
    #[must_use]
    pub fn current() -> Self {
        Self {
            report: schemars::schema_for!(CoordinatorReport),
            outcomes: [
                RunOutcome::Succeeded,
                RunOutcome::Failed,
                RunOutcome::Blocked,
            ]
            .iter()
            .map(ToString::to_string)
            .collect(),
        }
    }
}

impl WriteHuman for ReportSchema {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        let rendered = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        writeln!(w, "{rendered}")
    }
}

pub fn finish(ctx: &Ctx, input: FinishInput) -> Outcome<FinishOutcome> {
    let layout = discover_hall(ctx)?;
    let feature = FeatureName::new(input.feature)?;
    let plan = super::plan_path(ctx, &layout, &feature, input.plan.as_deref());
    super::import_legacy(&layout, &feature, plan.clone())?;
    let _run_lock = super::lock_run(&layout, &feature)?;
    let mut receipt =
        RunReceipt::read(&layout, &feature)?.ok_or_else(|| super::run_missing(&feature))?;
    let (session_id, provider) = super::resolve_coordinator(&layout, &feature, &receipt)?;
    super::require_coordinating_thread(
        &receipt,
        ctx.t3_thread(),
        "execute.run_coordinated_elsewhere",
    )?;
    let report: CoordinatorReport = serde_json::from_str(
        &fs::read_text(&ctx.resolve(Utf8Path::new(&input.report_json)))?.ok_or_else(|| {
            Failure::blocked("execute.report_missing", "report JSON does not exist")
        })?,
    )
    .map_err(|error| Failure::blocked("execute.report_invalid", error.to_string()))?;
    report.validate()?;
    let outcome = RunOutcome::parse(&input.outcome)?;

    let pinned_path = ctx.resolve(&receipt.plan_path);
    super::require_run_plan(
        &layout,
        &mut receipt,
        &pinned_path,
        (session_id.clone(), provider),
        Some(&report),
    )?;
    if input.plan.is_some() && plan != pinned_path {
        super::require_plan_approval(&layout, &feature, &PlanIdentity::require(&plan)?)?;
    }
    let inconsistencies = report.consistency(outcome);
    if !inconsistencies.is_empty() {
        let codes: Vec<&str> = inconsistencies.iter().map(|i| i.code()).collect();
        return Err(Failure::blocked(
            "execute.report_inconsistent",
            format!(
                "the report contradicts outcome `succeeded`: {}",
                codes.join(", ")
            ),
        )
        .fix(FixAction::safe(
            "execute.report_consistent",
            "Correct the report and resubmit, or finish with `--outcome failed` or `--outcome blocked`.",
        )));
    }
    let diff = snapshot::diff(&receipt.baseline)?;
    let now = rfc3339_now();
    if outcome == RunOutcome::Blocked {
        receipt.block(report, diff, session_id, provider, now)?;
        receipt.write(&layout)?;
    } else {
        receipt.terminate(outcome, report, diff, session_id, provider, now)?;
        receipt.write(&layout)?;
        run::archive_current(&layout, &feature)?;
    }
    Ok(Report::new(FinishOutcome {
        receipt_path: run::current_path(&layout, &feature),
        feature,
        receipt,
    }))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/execute/finish.rs"]
mod tests;
