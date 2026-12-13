//! `ivar doctor` — diagnose the hall and suggest fixes.

// ---------------------------------------------------------------------------
// `ivar doctor` — diagnose the hall and suggest fixes.
// ---------------------------------------------------------------------------

use std::collections::{BTreeMap, HashSet};
use std::io;

use serde::Serialize;

use crate::action::context::capabilities::{self, ContextCapabilities};
use crate::domain::feature::{Feature, RunReceipt, RunStatus, WorktreeState};
use crate::domain::finding::{Finding, Summary};
use crate::domain::mcp::{AuthRequirement, CredentialState};
use crate::domain::name::{FeatureName, RepoName};
use crate::domain::provider::Provider;
use crate::error::{Failure, Outcome, Report, WriteHuman};
use crate::git::{self, Git, TargetState, WorktreeEntry};
use crate::harness::commands::{
    self, Inspection as CommandInspection, Integrity as CommandIntegrity,
};
use crate::harness::config::{build_block, instructions};
use crate::harness::skills::{self, Inspection as SkillInspection, Integrity as SkillIntegrity};
use crate::infra::fs;
use crate::providers;
use crate::store::graph::db::GraphDb;
use crate::store::graph::schema::SCHEMA_VERSION;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

use super::Ctx;
use super::{discover_hall, read_manifest};
use crate::action::graph::reconcile::HallFacts;
use crate::action::session::base_view::{self, BaseView};
use camino::{Utf8Path, Utf8PathBuf};

mod agent_timers;
mod automation;
mod context;
mod database;
mod features;
mod graph;
mod hall_sync;
mod harness;
mod history;
pub(crate) mod mcp;
mod memory;
mod orphans;
mod pages;
mod repos;
mod scripts;

pub(crate) use features::feature_worktrees;
use features::{
    check_legacy_working_docs, diagnose_feature_state, diagnose_orphan_worktrees,
    diagnose_orphaned_runs,
};
use graph::graph_diagnoses;
pub use harness::diagnose_mcp_auth;
use harness::{
    diagnose_instructions, diagnose_provider_commands, diagnose_provider_skills, diagnose_t3_host,
};
pub use orphans::{BranchPullRequest, DoctorInput, GhLookup, PullRequestLookup, PullRequestState};
use orphans::{OrphanScan, OrphanSite, orphan_diagnosis};
use repos::diagnose_repos;

/// The schema `ivar doctor --json` declares. Bumped when a field changes
/// meaning, never for an added one.
const SCHEMA: &str = "ivar.doctor/1";

/// What `ivar doctor` found.
#[derive(Debug, Clone, Serialize)]
pub struct DoctorOutcome {
    /// The JSON schema of this output, `ivar.doctor/1`.
    pub schema: &'static str,
    /// The hall root.
    pub root: Utf8PathBuf,
    /// Every finding. Empty means a healthy hall.
    pub findings: Vec<Finding>,
    pub context_capabilities: Vec<ContextCapabilities>,
    /// Findings the hall's `context.suppressions` left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suppressed: Vec<Suppressed>,
    /// The id of this run in the findings history, when it was recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<i64>,
    /// What changed since the run `--since` names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<history::SinceReport>,
    /// Warnings absent from the `--since` baseline, which `--strict` fails on.
    #[serde(skip)]
    pub new_warnings: usize,
    /// How many findings of each severity.
    pub summary: Summary,
    /// PID of the live graph watch leader, if one is running.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graph_watch_leader: Option<u32>,
    /// Orphan worktrees `--fix` removed. Empty without `--fix`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<Utf8PathBuf>,
    /// The one-time `ivar:policy` hint. Human output only: never in JSON.
    #[serde(skip)]
    pub policy_hint: Option<super::policy_hint::PolicyHint>,
}

impl DoctorOutcome {
    /// The outcome for `findings`, with its schema and summary filled in.
    #[must_use]
    pub fn new(
        root: Utf8PathBuf,
        findings: Vec<Finding>,
        graph_watch_leader: Option<u32>,
        removed: Vec<Utf8PathBuf>,
    ) -> Self {
        Self {
            schema: SCHEMA,
            root,
            summary: Summary::of(&findings),
            findings,
            context_capabilities: Vec::new(),
            suppressed: Vec::new(),
            run: None,
            since: None,
            new_warnings: 0,
            graph_watch_leader,
            removed,
            policy_hint: None,
        }
    }

    /// The process exit code: 1 for an error, or for a warning under
    /// `strict`; 0 otherwise. With `--since`, `strict` fails only on warnings
    /// that are new since the baseline. Without a baseline there is nothing to
    /// compare against, so `strict` fails on every warning.
    #[must_use]
    pub fn exit_code(&self, strict: bool) -> u8 {
        if strict && self.since.as_ref().is_some_and(|s| s.baseline.is_some()) {
            return u8::from(self.summary.error > 0 || self.new_warnings > 0);
        }
        self.summary.exit_code(strict)
    }
}

impl WriteHuman for DoctorOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        for capability in &self.context_capabilities {
            capability.write_human(w)?;
        }
        if !self.removed.is_empty() {
            writeln!(w, "Removed orphan worktrees:")?;
            for path in &self.removed {
                writeln!(w, "  - {path}")?;
            }
        }
        if self.findings.is_empty() {
            writeln!(w, "No problems found in {}.", self.root)?;
            if let Some(pid) = self.graph_watch_leader {
                writeln!(w, "Graph watcher: leader pid {pid}.")?;
            }
            return self.write_tail(w);
        }
        writeln!(w, "Problems in {}:", self.root)?;
        for finding in &self.findings {
            let origin = if finding.code.starts_with("context.") {
                format!(" ({})", finding.subject)
            } else {
                String::new()
            };
            writeln!(
                w,
                "  - [{}] {}{origin} — {}",
                finding.severity.as_str(),
                finding.code,
                finding.message
            )?;
            writeln!(w, "    fix: {}", finding.fix.action)?;
        }
        if let Some(pid) = self.graph_watch_leader {
            writeln!(w, "Graph watcher: leader pid {pid}.")?;
        }
        self.write_tail(w)
    }
}

impl DoctorOutcome {
    /// What was silenced and what changed since the baseline.
    fn write_tail(&self, w: &mut impl io::Write) -> io::Result<()> {
        if !self.suppressed.is_empty() {
            writeln!(w, "Suppressed by ivar.json: {}.", self.suppressed.len())?;
        }
        if let Some(since) = &self.since {
            since.write_human(w)?;
        }
        if let Some(hint) = &self.policy_hint {
            hint.write_human(w)?;
        }
        Ok(())
    }
}

/// A finding the hall silenced, and the reason it gave.
#[derive(Debug, Clone, Serialize)]
pub struct Suppressed {
    pub code: &'static str,
    pub subject: String,
    pub scope: String,
    pub reason: String,
}

/// Agent timer stamps. systemd timers are Linux-only, and a machine whose unit or
/// state directory, or ivar binary, is unknown has nothing installed to check.
fn installed_agent_timer_diagnoses(
    layout: &Layout,
    specs: &[crate::domain::agent::spec::AgentSpec],
) -> Vec<Finding> {
    if !cfg!(target_os = "linux") || !specs.iter().any(|spec| spec.catchup) {
        return Vec::new();
    }
    let (Ok(unit_dir), Ok(data_dir), Ok(ivar_bin)) = (
        crate::infra::systemd::user_unit_dir(),
        crate::infra::systemd::user_data_dir(),
        crate::action::agent::sync::current_ivar_bin(),
    ) else {
        return Vec::new();
    };
    agent_timers::catchup_stamp_diagnoses(layout, specs, &unit_dir, &data_dir, &ivar_bin)
}

/// Diagnose the hall with no network and no removals: [`doctor_with`] on the
/// default [`DoctorInput`].
pub fn doctor(ctx: &Ctx) -> Outcome<DoctorOutcome> {
    doctor_with(ctx, &DoctorInput::default(), &GhLookup)
}

/// Diagnose the hall. `status` says *how healthy*; `doctor` says *what is
/// wrong and what to do about it*. Without `input.fix` the one write is
/// moving a legacy graph out of `memory.db`; every other check is read-only.
/// With it, orphan worktrees classified safe are removed too.
///
/// `prs` is asked about orphan branches only when `input.github` is set — it
/// is a network call, and the user has to have asked for it.
pub fn doctor_with(
    ctx: &Ctx,
    input: &DoctorInput,
    prs: &impl PullRequestLookup,
) -> Outcome<DoctorOutcome> {
    let baseline = input
        .since
        .as_deref()
        .map(history::parse_baseline)
        .transpose()?;
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;
    let git = git::System;
    let hall_is_git = git::inside_work_tree(layout.root());

    let mut findings = diagnose_repos(&manifest, &layout, &git)?;
    findings.extend(diagnose_provider_commands(&manifest, &layout));
    findings.extend(diagnose_provider_skills(&manifest, &layout));
    match crate::action::skill::doctor::doctor(ctx) {
        Ok(report) => findings.extend(report.value.problems),
        Err(failure) => findings.push(Finding::new(
            "skill.inspect_failed",
            "skills",
            failure.what,
            "Run `ivar skill doctor` to diagnose hall skills.",
        )),
    }
    findings.extend(diagnose_instructions(&manifest, &layout, hall_is_git));
    findings.extend(database::database_diagnoses(&layout, &manifest));
    findings.extend(memory::memory_capture_diagnoses(&layout, &manifest));
    findings.extend(memory::gateway_diagnoses(&manifest));
    findings.extend(pages::page_diagnoses(&layout, hall_is_git));
    findings.extend(scripts::script_diagnoses(&layout));
    findings.extend(automation::automation_diagnoses(&layout));
    findings.extend(graph_diagnoses(&layout, &manifest, &git));
    findings.extend(hall_sync::hall_sync_diagnoses(&layout, &git));
    findings.extend(diagnose_orphaned_runs(&layout)?);
    let scan = OrphanScan {
        prs: input.github.then_some(prs),
        fix: input.fix,
    };
    let orphans = diagnose_orphan_worktrees(&layout, &manifest, &git, &scan);
    findings.extend(orphans.findings);
    findings.extend(diagnose_feature_state(&layout, &git));
    findings.extend(diagnose_mcp_auth(&manifest, &providers::credential_state));
    findings.extend(mcp::mcp_name_diagnoses(&layout, &manifest));
    findings.extend(diagnose_t3_host(&manifest, &layout));
    findings.extend(harness::diagnose_codex_trust(&manifest, &layout));
    let agent_files = crate::store::agent::list_files(&layout)?;
    let agent_specs: Vec<_> = agent_files
        .iter()
        .filter_map(|file| crate::store::agent::parse(file).ok())
        .collect();
    findings.extend(crate::action::agent::requirements::diagnose_agents_present(
        &agent_specs,
        !agent_files.is_empty(),
        &crate::action::agent::requirements::system_probes(),
    ));
    findings.extend(installed_agent_timer_diagnoses(&layout, &agent_specs));
    check_legacy_working_docs(&layout, &mut findings)?;

    let evaluation = context::evaluate(
        ctx,
        &layout,
        &manifest,
        &findings,
        crate::action::memory::drain::epoch_secs_now(),
    );
    findings.extend(evaluation.findings);
    let silenced = context::suppress(&manifest, &mut findings, evaluation.inventory_ran);

    let graph_watch_leader = crate::action::graph::watch::lease::leader_pid(&layout);
    let mut outcome = DoctorOutcome::new(
        layout.root().to_path_buf(),
        findings,
        graph_watch_leader,
        orphans.removed,
    );
    outcome.policy_hint = super::policy_hint::pending(&layout);
    outcome.suppressed = silenced
        .into_iter()
        .map(|(suppression, finding)| Suppressed {
            code: finding.code,
            subject: finding.subject,
            scope: suppression.scope,
            reason: suppression.reason,
        })
        .collect();
    if !input.no_history {
        history::record_and_compare(
            &layout,
            &mut outcome,
            baseline.as_ref(),
            evaluation.inventory_ran,
        );
    }
    let active = capabilities::current_provider(ctx);
    outcome.context_capabilities = Provider::SELECTABLE
        .into_iter()
        .filter(|provider| {
            Some(*provider) == active || manifest.providers().available().contains(provider)
        })
        .flat_map(capabilities::for_provider)
        .collect();
    Ok(Report::new(outcome))
}
