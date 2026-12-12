//! `ivar plan lint <feature>` — the mechanical checks on a feature's task
//! packets, run before a reviewer reads them.
//!
//! The rules live in [`crate::domain::plan_lint`]; this verb gathers what they
//! read — `plan.md`, `tasks/*.md`, and the declared repos' base views — and
//! reports each problem as a warning with its own code, so a clean run exits
//! `0` and a run with problems exits `1`.

use std::io;

use camino::Utf8PathBuf;
use serde::Serialize;

use crate::action::context::inspect::{DEFAULT_MODEL, InspectInput, inventory};
use crate::domain::context::profile::Layers;
use crate::domain::name::{FeatureName, RepoName};
use crate::domain::plan_lint::{self, Finding, PacketSource, RepoFiles};
use crate::error::{Failure, FixAction, Outcome, Report, Warning, WriteHuman};
use crate::infra::fs;
use crate::store::layout::Layout;

use super::super::{discover_hall, read_manifest};
use crate::action::Ctx;

/// What `ivar plan lint` needs.
#[derive(Debug, Clone)]
pub struct LintInput {
    /// The feature whose task packets to check.
    pub feature: String,
    /// Leave user-level skills and plugins out of the context catalog, so the
    /// check reads only the hall.
    pub hall_only: bool,
}

/// What `ivar plan lint` checked. Each problem is a warning on the report.
#[derive(Debug, Clone, Serialize)]
pub struct LintOutcome {
    /// The hall root this ran against.
    pub root: Utf8PathBuf,
    /// The feature.
    pub feature: FeatureName,
    /// The packet files checked, in name order.
    pub packets: Vec<String>,
    /// How many problems were found.
    pub problems: usize,
}

impl WriteHuman for LintOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        let count = self.packets.len();
        if self.problems == 0 {
            writeln!(
                w,
                "Linted {count} task packet(s) of `{}`: no problems",
                self.feature
            )
        } else {
            writeln!(
                w,
                "Linted {count} task packet(s) of `{}`: {} problem(s)",
                self.feature, self.problems
            )
        }
    }
}

/// The declared repos' base views, asked about a path a packet names.
struct BaseViews(Vec<(RepoName, Utf8PathBuf)>);

impl RepoFiles for BaseViews {
    fn len(&self, path: &str) -> Result<Option<u64>, Failure> {
        let qualified = path.split_once(':');
        for (repo, root) in &self.0 {
            let (path, rooted) = match qualified {
                Some((qualifier, relative))
                    if qualifier == repo.as_str()
                        && crate::action::context::task_sources::relative(relative) =>
                {
                    (relative, None)
                }
                Some(_) => continue,
                None => (
                    path,
                    path.strip_prefix(repo.as_str())
                        .and_then(|rest| rest.strip_prefix('/')),
                ),
            };
            for candidate in std::iter::once(path).chain(rooted) {
                let full = root.join(candidate);
                if let Some(meta) = fs::stat(&full)?
                    && meta.is_file()
                {
                    return Ok(Some(meta.len()));
                }
            }
        }
        Ok(None)
    }
}

/// Lint `input.feature`'s task packets.
///
/// Blocked when the feature has no `plan.md` or no packets under `tasks/`:
/// there is nothing to check, and a clean exit would say otherwise.
pub fn lint(ctx: &Ctx, input: LintInput) -> Outcome<LintOutcome> {
    let layout = discover_hall(ctx)?;
    let feature = FeatureName::new(input.feature)?;
    super::approve::require_feature(&layout, &feature)?;

    let dir = layout.plan_dir(&feature);
    let plan = fs::read_text(&dir.join("plan.md"))?.ok_or_else(|| {
        Failure::blocked("plan.artifact_missing", "`plan.md` does not exist")
            .expected("a plan whose task packets can be checked")
            .actual("`plan.md` is absent")
            .fix(FixAction::safe(
                "plan.create_first",
                format!("Scaffold the feature's plans with `ivar plan create {feature}`."),
            ))
    })?;
    let packets = super::identity::read_packets(&dir.join("tasks"))?;
    if packets.is_empty() {
        return Err(Failure::blocked(
            "plan.no_packets",
            format!("`{feature}` has no task packets under `tasks/`"),
        )
        .expected("task packets at `tasks/NN-<semantic-task-name>.md`")
        .actual("`tasks/` is absent or holds no `.md` file")
        .fix(FixAction::safe(
            "plan.write_packets",
            "Generate the task packets, then lint again.",
        )));
    }

    let declared = super::plan_declared_repos(&layout, &feature)?;
    let repos: Vec<_> = read_manifest(&layout)?
        .repos()
        .iter()
        .filter(|repo| declared.contains(repo.name()))
        .cloned()
        .collect();
    let roots = super::base_view_roots(&layout, &feature, &repos)?;
    let views = BaseViews(roots);
    let files: Option<&dyn RepoFiles> = (!views.0.is_empty()).then_some(&views);

    let mut findings = plan_lint::lint(&plan, &packets, files)?;
    let mut inventory_warning = None;
    if plan_lint::declares_context(&packets) {
        match context_catalog(ctx, &layout, &feature, &packets, input.hall_only) {
            Ok(catalog) => findings.extend(plan_lint::lint_context(&packets, &catalog)),
            Err(failure) => inventory_warning = Some(failure),
        }
    }
    let outcome = LintOutcome {
        root: layout.root().to_path_buf(),
        feature,
        packets: packets.into_iter().map(|packet| packet.file).collect(),
        problems: findings.len(),
    };
    let mut warnings: Vec<Warning> = findings.iter().map(warning).collect();
    if let Some(failure) = inventory_warning {
        warnings.push(Warning::new(
            "plan.lint.context_unchecked",
            outcome.feature.to_string(),
            format!(
                "the Context sections were not checked: the context inventory failed: {}",
                failure.what
            ),
        ));
    }
    Ok(Report::with_warnings(outcome, warnings))
}

/// The profiles and source ids a `**Context:**` entry may name.
fn context_catalog(
    ctx: &Ctx,
    layout: &Layout,
    feature: &FeatureName,
    packets: &[PacketSource],
    hall_only: bool,
) -> Result<plan_lint::ContextCatalog, Failure> {
    let layers = Layers {
        hall: read_manifest(layout)?.context_profiles(),
        local: crate::store::local_overlay::read(layout)?,
    };
    let input = InspectInput {
        hall_only,
        ..InspectInput::default()
    };
    let records = inventory(ctx, layout, &input, DEFAULT_MODEL)?;
    let mut sources = crate::action::context::task_sources::static_ids(layout, feature)?;
    sources.extend(records.into_iter().map(|record| record.id));
    let resolved = crate::action::context::task_sources::resolve(layout, feature, packets)?;
    Ok(plan_lint::ContextCatalog {
        resolved,
        profiles: layers.names().into_iter().collect(),
        sources,
    })
}

/// Apply the packet rules that depend only on the plan and packet text.
/// Plans without packets can still be approved.
pub(super) fn require_structural_packets(
    plan: &str,
    packets: &[PacketSource],
) -> Result<(), Failure> {
    if packets.is_empty() {
        return Ok(());
    }

    let findings = plan_lint::lint(plan, packets, None)?;
    if findings.is_empty() {
        return Ok(());
    }

    Err(Failure::blocked(
        "plan.invalid_packets",
        format!("the plan has {} task packet problem(s)", findings.len()),
    )
    .actual(
        findings
            .iter()
            .map(|finding| format!("{}: {}: {}", finding.subject, finding.code, finding.message))
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .fix(FixAction::safe(
        "plan.fix_packets",
        "Fix the reported packet problems, then run the plan approval again.",
    )))
}

fn warning(finding: &Finding) -> Warning {
    Warning::new(
        finding.code,
        finding.subject.clone(),
        format!("{}: {}", finding.code, finding.message),
    )
}

#[cfg(test)]
#[path = "../../../tests/unit/action/plan/lint.rs"]
mod tests;
