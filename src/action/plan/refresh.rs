//! `ivar plan refresh <feature>` — copy a feature planned in Linear again.
//!
//! Writes `requirements.md`, `analysis.md` and the contract blocks of `plan.md`
//! and `tasks/*.md` as Linear has them now, and says what changed. Approvals
//! are not touched: a gate whose file changed reads as `needs-revision` through
//! the same rule as any edited file, and only a person approves it again.

use std::io;

use camino::Utf8PathBuf;
use serde::Serialize;

use super::{approve::require_feature, load_approvals, reconciled};
use crate::action::linear::{self, LinearSource};
use crate::action::{Ctx, discover_hall};
use crate::domain::feature::{Feature, Gate, GateState};
use crate::domain::linear::{Comparison, Issue, copied_from, issue_id};
use crate::domain::name::FeatureName;
use crate::error::{Failure, FixAction, Outcome, Report, Warning, WriteHuman};
use crate::infra::fs;
use crate::store::feature::linear::LinearLink;
use crate::store::layout::Layout;

/// What `ivar plan refresh` needs.
#[derive(Debug, Clone)]
pub struct RefreshInput {
    pub feature: String,
    /// Compare and write nothing.
    pub check: bool,
    /// The link of the document that holds the analysis.
    pub analysis: Option<String>,
}

/// What `ivar plan refresh` did.
#[derive(Debug, Clone, Serialize)]
pub struct RefreshOutcome {
    pub root: Utf8PathBuf,
    pub feature: FeatureName,
    pub linear: LinearSource,
    /// Whether the changed files were written.
    pub written: bool,
    /// The files that differ from Linear, relative to the feature's directory.
    pub files: Vec<String>,
    /// The difference, one unified diff per file.
    pub diff: String,
    /// The gates that were approved and now need a new approval.
    pub needs_approval: Vec<Gate>,
    /// Whether something differs that no refresh fixes. The warnings say what.
    #[serde(skip)]
    pub has_problems: bool,
}

impl WriteHuman for RefreshOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        self.linear.write_human(w)?;
        if self.files.is_empty() {
            let state = if self.has_problems {
                "has nothing to copy, and something to fix by hand"
            } else {
                "is equal to Linear"
            };
            return writeln!(w, "`{}` {state}", self.feature);
        }
        writeln!(w, "{}", self.diff)?;
        let verb = if self.written { "Updated" } else { "Differs" };
        writeln!(w, "{verb}: {}", self.files.join(", "))?;
        for gate in &self.needs_approval {
            writeln!(
                w,
                "Approve again, once the person accepts it: `ivar plan approve {} {gate}`",
                self.feature
            )?;
        }
        Ok(())
    }
}

/// Copy the issue of `input.feature` again, or only compare with `check`.
///
/// # Errors
///
/// [`Failure`] when the feature is planned on disk, when Linear cannot be read,
/// and when a file to write was written by hand.
pub fn refresh(ctx: &Ctx, input: RefreshInput) -> Outcome<RefreshOutcome> {
    let layout = discover_hall(ctx)?;
    let feature = FeatureName::new(input.feature)?;
    require_feature(&layout, &feature)?;
    if let Some(record) = Feature::read(&layout, &feature)? {
        crate::action::feature::ensure_not_fully_integrated(&layout, &record)?;
    }
    let before = reconciled(&load_approvals(&layout, &feature)?, &layout, &feature)?;
    let mut link = link_or_copy(&layout, &feature)?;
    let issue = linear::read_issue(&layout, &link.issue)?;
    link.issue.clone_from(&issue.task.identifier);
    link.url.clone_from(&issue.task.url);
    if let Some(raw) = &input.analysis {
        link.analysis = Some(attached(&issue, raw)?);
    }

    let found = linear::compare(&layout, &feature, &link, &issue, Gate::Plan)?;
    if !input.check {
        write(&layout, &feature, &found)?;
        // Read again: a command may have recorded a skip while Linear answered.
        if let Some(now) = LinearLink::read(&layout, &feature)? {
            link.skipped = now.skipped;
        }
        link.write(&layout, &feature)?;
    }
    let after = reconciled(&before, &layout, &feature)?;
    let needs_approval = Gate::ALL
        .into_iter()
        .filter(|gate| {
            before.state(*gate) == Some(GateState::Approved)
                && after.state(*gate) != Some(GateState::Approved)
        })
        .collect();

    let mut warnings: Vec<Warning> = found
        .problems
        .iter()
        .map(|problem| Warning::new("linear.problem", feature.as_str(), problem))
        .collect();
    if input.check && !found.changes.is_empty() {
        warnings.push(Warning::new(
            "linear.differs",
            feature.as_str(),
            format!("run `ivar plan refresh {feature}` to copy it again"),
        ));
    }
    warnings.extend(linear::notices(&issue));
    Ok(Report::with_warnings(
        RefreshOutcome {
            root: layout.root().to_path_buf(),
            feature,
            linear: LinearSource::from(&link),
            written: !input.check,
            files: found.changes.iter().map(|c| c.file.clone()).collect(),
            diff: linear::diff(&found),
            needs_approval,
            has_problems: !found.problems.is_empty(),
        },
        warnings,
    ))
}

/// The link on disk, or one made again from the address the copy names.
fn link_or_copy(layout: &Layout, feature: &FeatureName) -> Result<LinearLink, Failure> {
    if let Some(link) = LinearLink::read(layout, feature)? {
        return Ok(link);
    }
    let Some(url) = linear::copied_url(layout, feature)? else {
        return Err(Failure::blocked(
            "linear.not_linked",
            format!("`{feature}` is planned on disk: it has no Linear issue"),
        )
        .fix(FixAction::safe(
            "linear.create_from_issue",
            "Edit its files here. A feature is planned in Linear from its creation: `ivar feature create <name> --issue <ID>`.",
        )));
    };
    let id = issue_id(&url).ok_or_else(|| {
        Failure::blocked(
            "linear.link_missing",
            format!("the copy of `{feature}` does not say which issue it came from"),
        )
        .expected("an issue in the `Copied from Linear` line of the copy")
        .fix(FixAction::unsafe_(
            "linear.name_issue",
            format!(
                "Write the issue's identifier in that line, then run `ivar plan refresh {feature}`."
            ),
        ))
    })?;
    let short = !fs::is_file(&layout.plan_dir(feature).join("requirements.md"))?;
    Ok(LinearLink::new(id, url, short))
}

fn attached(issue: &Issue, link: &str) -> Result<String, Failure> {
    if let Some(document) = issue.document(link) {
        return Ok(document.id.clone());
    }
    let id = &issue.task.identifier;
    let documents: Vec<String> = issue
        .documents
        .iter()
        .filter(|document| !document.trashed)
        .map(|document| format!("{} ({})", document.title, document.url))
        .collect();
    let actual = if documents.is_empty() {
        format!("{id} has no document")
    } else {
        format!("the documents of {id}: {}", documents.join(", "))
    };
    Err(Failure::blocked(
        "linear.analysis_not_attached",
        format!("`{link}` is not a document of {id}"),
    )
    .expected("a document attached to the issue itself")
    .actual(actual)
    .fix(FixAction::safe(
        "linear.attach_analysis",
        "Create the document on the issue in Linear, then pass its link.",
    )))
}

fn write(layout: &Layout, feature: &FeatureName, found: &Comparison) -> Result<(), Failure> {
    let dir = layout.plan_dir(feature);
    let by_hand = found.changes.iter().find(|change| {
        matches!(change.file.as_str(), "requirements.md" | "analysis.md")
            && change
                .old
                .as_deref()
                .is_some_and(|old| copied_from(old).is_none())
    });
    if let Some(change) = by_hand {
        return Err(linear::local_text(feature, &change.file));
    }
    for change in &found.changes {
        fs::write_atomic(&dir.join(&change.file), change.new.as_bytes())?;
    }
    Ok(())
}
