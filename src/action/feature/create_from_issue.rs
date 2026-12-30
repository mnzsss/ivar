//! `ivar feature create <name> --issue <ID|URL>` — start a feature planned in
//! Linear.
//!
//! The feature is the one plain `create` makes, plus the link to its issue and,
//! unless it takes the short path, `requirements.md` copied from the issue. The
//! feature record is written last, so a failure leaves no feature behind; plain
//! `create` refuses the link it can leave.

use super::create::{CreateInput, CreateOutcome, prepare};
use super::{lifecycle, relations};
use crate::action::{Ctx, discover_hall, linear};
use crate::domain::linear::{Issue, copied_from, issue_id, requirements};
use crate::domain::name::FeatureName;
use crate::error::{Failure, FixAction, Outcome, Report};
use crate::infra::fs;
use crate::store::feature::linear::LinearLink;
use crate::store::layout::Layout;

/// Create the feature of `input`, planned from `issue`.
///
/// Refused when the issue is in progress, when another open feature has it, and
/// when Linear cannot be read: there would be nothing to copy.
pub fn create(ctx: &Ctx, issue: &str, short: bool, input: CreateInput) -> Outcome<CreateOutcome> {
    let layout = discover_hall(ctx)?;
    let id = issue_id(issue).ok_or_else(|| {
        Failure::blocked(
            "linear.invalid_issue",
            format!("`{issue}` names no Linear issue"),
        )
        .expected("an identifier such as `ABC-123`, or the link of an issue")
    })?;
    // Before the name is checked: a feature of this issue is one to continue,
    // whatever name it has.
    refuse_taken(&layout, &id)?;
    let feature = prepare(&layout, input)?;
    let name = feature.name.clone();
    let copy = layout.plan_dir(&name).join("requirements.md");
    if !short && fs::read_text(&copy)?.is_some_and(|text| copied_from(&text).is_none()) {
        return Err(linear::local_text(&name, "requirements.md"));
    }

    let issue = linear::read_issue(&layout, &id)?;
    // An issue that moved to another team answers with its new identifier.
    refuse_taken(&layout, &issue.task.identifier)?;
    refuse_in_use(&issue)?;

    let link = LinearLink::new(issue.task.identifier.clone(), issue.task.url.clone(), short);
    link.write(&layout, &name)?;
    if !short {
        fs::write_atomic(&copy, requirements(&issue).as_bytes())?;
    }
    feature.write(&layout)?;

    Ok(Report::with_warnings(
        CreateOutcome::new(&layout, feature, Some(linear::LinearSource::from(&link))),
        linear::notices(&issue),
    ))
}

/// One open feature per issue: two would approve two copies of one text.
fn refuse_taken(layout: &Layout, id: &str) -> Result<(), Failure> {
    for other in relations::read_all(layout)? {
        // The link of a closed feature stops nobody, and a plan ivar cannot
        // read closes nothing.
        let closed = matches!(lifecycle::read_close(layout, &other.name), Ok(Some(_)));
        if !closed && LinearLink::read(layout, &other.name)?.is_some_and(|link| link.issue == id) {
            return Err(taken_by(id, &other.name));
        }
    }
    Ok(())
}

fn taken_by(id: &str, owner: &FeatureName) -> Failure {
    let command = format!("ivar session start {owner}");
    Failure::blocked(
        "linear.issue_taken",
        format!("{id} already has a feature here: `{owner}`"),
    )
    .fix(
        FixAction::safe(
            "linear.use_feature",
            format!("Continue it with `{command}`, or close it first."),
        )
        .command(command),
    )
}

/// An issue in progress is in use, here or on another machine.
fn refuse_in_use(issue: &Issue) -> Result<(), Failure> {
    if !issue.task.in_progress() {
        return Ok(());
    }
    Err(Failure::blocked(
        "linear.issue_in_use",
        format!("{} is in progress in Linear", issue.task.identifier),
    )
    .expected("an issue nobody started")
    .actual(format!("its status is `{}`", issue.task.status))
    .fix(FixAction::unsafe_(
        "linear.ask_who_has_it",
        "Ask the person who is on it. When nobody is, move the issue back to the queue in Linear and run the command again.",
    )))
}
