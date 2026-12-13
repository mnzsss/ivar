//! `ivar context optimize`: propose where context should live, show the exact
//! edit, and apply only what the user approves.
//!
//! Proposing reads the hall and writes only the proposal files under
//! `.ivar/context/proposals/`. Applying writes hall files only, after backing
//! each one up; a repo file is never written, its proposal becomes a plan
//! draft in a feature. See `docs/guides/context-optimize.md`.

use std::io;

use serde::Serialize;

use crate::action::{Ctx, discover_hall};
use crate::domain::context::proposal::Proposal;
use crate::error::{Outcome, Report, Warning, WriteHuman};
use crate::store::context_proposals as store;

mod apply;
mod build;
mod guard;

/// The schema name of `--json`.
pub const SCHEMA: &str = "ivar.context.optimize/1";

#[derive(Debug, Clone, Default)]
pub struct OptimizeInput {
    /// Proposal ids to apply. Empty proposes (and is the dry run).
    pub apply: Vec<String>,
    /// Apply without asking. Required when nobody can be asked.
    pub yes: bool,
    /// The feature a repo-file proposal becomes a plan draft in.
    pub feature: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OptimizeReport {
    pub schema: &'static str,
    /// `propose` or `apply`.
    pub mode: &'static str,
    /// The proposals shown, best first. Empty when applying.
    pub proposals: Vec<Proposal>,
    /// Evidence that was not there, reported and never collected here.
    pub missing_evidence: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub apply: Option<apply::ApplyReport>,
}

/// Propose, or with `input.apply` apply.
pub fn run(ctx: &Ctx, input: &OptimizeInput) -> Outcome<OptimizeReport> {
    let layout = discover_hall(ctx)?;
    if input.apply.is_empty() {
        let built = build::propose(ctx, &layout)?;
        store::replace_deterministic(&layout, &built.proposals)?;
        return Ok(Report::new(OptimizeReport {
            schema: SCHEMA,
            mode: "propose",
            proposals: built.proposals,
            missing_evidence: built.missing_evidence,
            apply: None,
        }));
    }
    let report = apply::run(ctx, &layout, input)?;
    let mut warnings = Vec::new();
    for refused in &report.refused {
        warnings.push(Warning::new(
            "optimize.refused",
            refused.id.clone(),
            format!("{} ({})", refused.reason, refused.code),
        ));
    }
    for failed in &report.failed {
        warnings.push(Warning::new(
            "optimize.failed",
            failed.id.clone(),
            failed.reason.clone(),
        ));
    }
    if report.validation.status == "failed" {
        warnings.push(Warning::new(
            "optimize.validation_failed",
            "validation",
            "the checks that ran after the apply found new problems; restore with the commands in the report",
        ));
    }
    Ok(Report::with_warnings(
        OptimizeReport {
            schema: SCHEMA,
            mode: "apply",
            proposals: Vec::new(),
            missing_evidence: Vec::new(),
            apply: Some(report),
        },
        warnings,
    ))
}

impl WriteHuman for OptimizeReport {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        if let Some(report) = &self.apply {
            return report.write_human(w);
        }
        if self.proposals.is_empty() {
            writeln!(
                w,
                "Nothing to propose: no finding has a destination to name."
            )?;
        }
        for proposal in &self.proposals {
            let kind = if proposal.applicable {
                "edit"
            } else {
                "recommendation"
            };
            writeln!(w, "{}  {kind}  ({:?})", proposal.id, proposal.layer)?;
            writeln!(w, "  origin:      {}", proposal.origin.path)?;
            writeln!(
                w,
                "  destination: {} ({}{})",
                proposal.destination.path,
                proposal.destination.kind,
                if proposal.destination.exists {
                    ""
                } else {
                    ", new"
                }
            )?;
            writeln!(w, "  reason:      {}", proposal.reason)?;
            writeln!(w, "  evidence:    {}", proposal.evidence.join(", "))?;
            if let Some(edit) = &proposal.edit {
                for line in edit.lines() {
                    writeln!(w, "    {line}")?;
                }
            }
        }
        for gap in &self.missing_evidence {
            writeln!(w, "Missing evidence: {gap}")?;
        }
        let editable = self.proposals.iter().filter(|p| p.applicable).count();
        writeln!(
            w,
            "No hall, memory or config file was changed; the proposals are saved under .ivar/context/proposals/."
        )?;
        if editable > 0 {
            writeln!(
                w,
                "Apply the ones you approve with `ivar context optimize --apply <id>...`."
            )?;
        }
        Ok(())
    }
}
