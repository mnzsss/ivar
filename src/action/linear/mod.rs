//! Features planned from a Linear issue: reading the issue and refusing to go
//! on when the copy on disk is not what Linear has now.
//!
//! ivar only reads. The agent writes the issue, its documents and its
//! sub-issues with the tools it already has. A feature with no
//! `planning/linear.json` is planned on disk, and nothing here touches the
//! network for it.

use std::io;

use serde::Serialize;

use crate::action::Ctx;
use crate::action::plan::identity::read_packets;
use crate::domain::context::proposal::unified_diff;
use crate::domain::feature::Gate;
use crate::domain::linear::{Comparison, Files, Issue, Source, copied_from};
use crate::domain::name::FeatureName;
use crate::domain::session::rfc3339_now;
use crate::error::{Failure, FixAction, Warning};
use crate::infra::fs;
use crate::store::feature::linear::{LinearLink, SkippedCheck};
use crate::store::layout::Layout;

mod read;

pub(crate) use read::issue as read_issue;

/// The issue a feature is planned from, as the outcomes show it.
#[derive(Debug, Clone, Serialize)]
pub struct LinearSource {
    pub issue: String,
    pub url: String,
    /// How many times a person went on without comparing with Linear.
    #[serde(skip_serializing_if = "is_zero")]
    pub skipped_checks: usize,
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde's signature")]
const fn is_zero(count: &usize) -> bool {
    *count == 0
}

impl From<&LinearLink> for LinearSource {
    fn from(link: &LinearLink) -> Self {
        Self {
            issue: link.issue.clone(),
            url: link.url.clone(),
            skipped_checks: link.skipped.len(),
        }
    }
}

impl LinearSource {
    pub(crate) fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        write!(w, "Planned in Linear: {} ({})", self.issue, self.url)?;
        if self.skipped_checks > 0 {
            write!(w, ", {} check(s) skipped", self.skipped_checks)?;
        }
        writeln!(w)
    }
}

/// What the read-only commands show of `feature`'s issue. Never the network.
pub(crate) fn source(
    layout: &Layout,
    feature: &FeatureName,
) -> Result<Option<LinearSource>, Failure> {
    Ok(LinearLink::read(layout, feature)?.as_ref().map(Into::into))
}

/// The link of `feature`, or `None` for one planned on disk. A copy whose link
/// is gone is refused: treating it as a disk feature would stop the comparison
/// without telling anyone.
pub(crate) fn link(layout: &Layout, feature: &FeatureName) -> Result<Option<LinearLink>, Failure> {
    if let Some(link) = LinearLink::read(layout, feature)? {
        return Ok(Some(link));
    }
    let Some(url) = copied_url(layout, feature)? else {
        return Ok(None);
    };
    let command = format!("ivar plan refresh {feature}");
    Err(Failure::blocked(
        "linear.link_missing",
        format!("`{feature}` was copied from Linear, but its link to the issue is gone"),
    )
    .expected(format!("`{}`", layout.linear_link(feature)))
    // Escaped: the address comes from a file that travels between machines.
    .actual(format!("a copy of {} with no link", url.escape_debug()))
    .fix(
        FixAction::safe(
            "linear.restore_link",
            format!("Run `{command}`: it writes the link again from the copy."),
        )
        .command(command),
    ))
}

/// The address `requirements.md` or `analysis.md` says it was copied from.
pub(crate) fn copied_url(
    layout: &Layout,
    feature: &FeatureName,
) -> Result<Option<String>, Failure> {
    for file in ["requirements.md", "analysis.md"] {
        let text = fs::read_text(&layout.plan_dir(feature).join(file))?;
        if let Some(url) = text.as_deref().and_then(copied_from) {
            return Ok(Some(url.to_owned()));
        }
    }
    Ok(None)
}

/// Compare the planning files of `feature` with `issue`, up to `gate`.
pub(crate) fn compare(
    layout: &Layout,
    feature: &FeatureName,
    link: &LinearLink,
    issue: &Issue,
    gate: Gate,
) -> Result<Comparison, Failure> {
    let dir = layout.plan_dir(feature);
    let files = Files {
        requirements: fs::read_text(&dir.join("requirements.md"))?,
        analysis: fs::read_text(&dir.join("analysis.md"))?,
        plan: fs::read_text(&dir.join("plan.md"))?,
        packets: read_packets(&dir.join("tasks"))?,
    };
    let source = Source {
        issue,
        short: link.short,
        analysis: link.analysis.as_deref(),
    };
    Ok(source.compare(&files, gate))
}

/// What lets a command go on: what the person should know, and the comparison
/// they chose to skip, still to be recorded.
#[derive(Debug, Default)]
#[must_use = "a skipped comparison has to be recorded"]
pub(crate) struct Unchanged {
    notices: Vec<Warning>,
    skipped: Option<SkippedCheck>,
}

impl Unchanged {
    /// Record the skipped comparison and return the notices. Call it after the
    /// command's last check and before its first lasting effect, a push
    /// included: a refused command went on with nothing.
    ///
    /// The link is read again, because it may have changed while ivar waited
    /// for Linear.
    pub(crate) fn record(
        self,
        layout: &Layout,
        feature: &FeatureName,
    ) -> Result<Vec<Warning>, Failure> {
        if let Some(skipped) = self.skipped
            && let Some(mut link) = link(layout, feature)?
        {
            link.skipped.push(skipped);
            link.write(layout, feature)?;
        }
        Ok(self.notices)
    }

    /// The notices alone, for a preview: it does nothing worth a record.
    pub(crate) fn into_notices(self) -> Vec<Warning> {
        self.notices
    }
}

/// Refuse when the text `gate` covers is not what Linear has now.
///
/// When Linear cannot be read the refusal has a code of its own, and
/// `--skip-linear-check "<reason>"` goes on, which [`Unchanged::record`] keeps
/// in the link. The flag never lifts a difference that ivar did see.
pub(crate) fn require_unchanged(
    ctx: &Ctx,
    layout: &Layout,
    feature: &FeatureName,
    gate: Gate,
    command: &str,
) -> Result<Unchanged, Failure> {
    let Some(link) = link(layout, feature)? else {
        return Ok(Unchanged::default());
    };
    let reason = ctx.skip_linear_check()?;
    let issue = match read_issue(layout, &link.issue) {
        Ok(issue) => issue,
        Err(failure) => {
            let Some(reason) = reason else {
                return Err(offer_skip(failure));
            };
            let went_on = Warning::new(
                "linear.check_skipped",
                feature.as_str(),
                format!("went on without comparing with Linear: {}", failure.what),
            );
            return Ok(Unchanged {
                notices: vec![went_on.advisory()],
                skipped: Some(SkippedCheck {
                    at: rfc3339_now(),
                    command: command.to_owned(),
                    reason: reason.to_owned(),
                    cause: failure.code.to_owned(),
                }),
            });
        }
    };
    let found = compare(layout, feature, &link, &issue, gate)?;
    if found.is_empty() {
        return Ok(Unchanged {
            notices: notices(&issue),
            skipped: None,
        });
    }
    Err(changed(feature, &link, &found))
}

/// [`Issue::notices`] as warnings that leave the exit code alone.
pub(crate) fn notices(issue: &Issue) -> Vec<Warning> {
    issue
        .notices()
        .into_iter()
        .map(|(code, what)| Warning::new(code, issue.task.identifier.as_str(), what).advisory())
        .collect()
}

/// The changes as a person reads them: one unified diff per file.
pub(crate) fn diff(found: &Comparison) -> String {
    let diffs: String = found
        .changes
        .iter()
        .map(|change| unified_diff(&change.file, change.old.as_deref(), &change.new))
        .collect();
    diffs.trim_end().to_owned()
}

/// A file to copy over was written here, not copied from Linear.
pub(crate) fn local_text(feature: &FeatureName, file: &str) -> Failure {
    Failure::blocked(
        "linear.local_text",
        format!("`{file}` of `{feature}` was written here, not copied from Linear"),
    )
    .expected("no file, or a copy of the Linear text")
    .fix(FixAction::unsafe_(
        "linear.move_text",
        "Put its text in Linear, delete the file, then run the command again.",
    ))
}

fn changed(feature: &FeatureName, link: &LinearLink, found: &Comparison) -> Failure {
    let command = format!("ivar plan refresh {feature}");
    let actual = std::iter::once(diff(found))
        .chain(found.problems.iter().cloned())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let files: Vec<&str> = found
        .changes
        .iter()
        .map(|change| change.file.as_str())
        .collect();
    let failure = Failure::blocked(
        "linear.changed",
        format!("`{feature}` is not what {} says in Linear now", link.issue),
    )
    .expected("the planning files equal to the text in Linear")
    .actual(actual)
    .details(serde_json::json!({ "files": files, "problems": found.problems }))
    .fix(
        FixAction::unsafe_(
            "linear.refresh",
            format!(
                "Show the difference to the person. When they accept it, run `{command}`, approve again, in order, every gate that `ivar plan status {feature}` shows as `needs-revision`, then run this command again: with a run open, it says how to accept the revision."
            ),
        )
        .command(command),
    );
    if found.problems.is_empty() {
        return failure;
    }
    failure.fix(FixAction::unsafe_(
        "linear.fix_problems",
        "A refresh does not fix a missing packet, a packet of a canceled sub-issue or an analysis with no document. Write the packet of the new sub-issue, remove the packet of the canceled one, or name the document with `ivar plan refresh --analysis <link>`.",
    ))
}

fn offer_skip(failure: Failure) -> Failure {
    failure.fix(FixAction::unsafe_(
        "linear.skip_check",
        "Only when the person decides to go on without comparing: repeat the command with `--skip-linear-check \"<reason>\"`.",
    ))
}

#[cfg(test)]
#[path = "../../../tests/support/fake_linear.rs"]
mod fake_linear;

#[cfg(test)]
#[path = "../../../tests/unit/action/linear/mod.rs"]
mod tests;
