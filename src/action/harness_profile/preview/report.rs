//! The sanitized projection of a plan: paths, actions and redacted managed
//! values, never a whole native file. The one exception is an instruction file
//! whose whole text the block takes over or gives back: its element shows that
//! file, redacted, as `before` or `after`.

use std::collections::BTreeSet;
use std::io::{self, Write};

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use super::{
    ManagedElement, PlannedTarget, ProfileOperation, ProfilePlan, TargetValue, preview_revision,
    preview_rollback, took_over,
};
use crate::action::Ctx;
use crate::action::harness_profile::home;
use crate::domain::sanitize::{SanitizeContext, redact_text};
use crate::error::{Outcome, Report, WriteHuman};
use crate::infra::hash;
use crate::store::harness_profile::{receipt, receipt::Kind, state};
use crate::store::layout::GlobalLayout;

#[derive(Debug, Serialize)]
pub(crate) struct Shown {
    operation: state::Operation,
    revision: String,
    repo_identity: String,
    fingerprint: Option<String>,
    active_receipt_id: Option<String>,
    active_revision: Option<String>,
    targets: Vec<Target>,
    elements: Vec<Element>,
    conflicts: Vec<Utf8PathBuf>,
    unsupported: Vec<String>,
}

#[derive(Debug, Serialize)]
struct Target {
    path: Utf8PathBuf,
    action: &'static str,
    requires_approval: bool,
}

#[derive(Debug, Serialize)]
struct Element {
    provider: &'static str,
    kind: &'static str,
    skill_id: Option<String>,
    path: Utf8PathBuf,
    action: &'static str,
    /// Absent when there is nothing, or when a conflict kept it from being read.
    #[serde(skip_serializing_if = "Option::is_none")]
    before: Option<Value>,
    after: Option<Value>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Value {
    File {
        size: usize,
        sha256: String,
        sanitized: Option<String>,
    },
    Link {
        target: Utf8PathBuf,
    },
}

pub(in crate::action::harness_profile) fn action(
    before: &TargetValue,
    after: &TargetValue,
) -> &'static str {
    match (before, after) {
        _ if before == after => "unchanged",
        (TargetValue::Missing, _) => "create",
        (_, TargetValue::Missing) => "remove",
        _ => "update",
    }
}

fn describe(value: &TargetValue, sanitize: &SanitizeContext) -> Option<Value> {
    match value {
        TargetValue::Missing => None,
        TargetValue::Link(target) => Some(Value::Link {
            target: target.clone(),
        }),
        TargetValue::File(bytes) => Some(Value::File {
            size: bytes.len(),
            sha256: hash::bytes(bytes),
            sanitized: std::str::from_utf8(bytes)
                .ok()
                .and_then(|text| redact_text(text, sanitize, sanitize.body_limit).ok()),
        }),
    }
}

/// The value to show as replaced by an element. An installation that takes over
/// the whole instruction file shows that file, while the element stays
/// `Missing`: a receipt holding the old text would make a rollback install it as
/// the block.
fn shown_before<'a>(
    operation: ProfileOperation,
    element: &'a ManagedElement,
    changes: &'a [PlannedTarget],
) -> &'a TargetValue {
    if operation != ProfileOperation::Apply
        || element.kind != Kind::Instructions
        || element.before != TargetValue::Missing
    {
        return &element.before;
    }
    changes
        .iter()
        .find(|change| {
            change.path == element.path
                && matches!(
                    (&change.before, &change.after),
                    (TargetValue::File(before), TargetValue::File(after))
                        if took_over(element.provider, before, after)
                )
        })
        .map_or(&element.before, |change| &change.before)
}

/// The value to show as written by an element. A removal that puts back the
/// replaced text shows the file it writes, while the element stays `Missing`
/// for the same reason as in [`shown_before`].
fn shown_after<'a>(
    restores: &BTreeSet<Utf8PathBuf>,
    element: &'a ManagedElement,
    changes: &'a [PlannedTarget],
) -> &'a TargetValue {
    changes
        .iter()
        .find(|change| change.path == element.path && restores.contains(&change.path))
        .map_or(&element.after, |change| &change.after)
}

fn show(home: &Utf8Path, report: Report<ProfilePlan>) -> Outcome<Shown> {
    let Report {
        value: plan,
        warnings,
        ..
    } = report;
    let layout = GlobalLayout::at(home);
    let sanitize = SanitizeContext::new(home.to_owned(), Vec::new());
    let active = receipt::read_installed(&layout)?;
    let operation = match plan.operation {
        ProfileOperation::Apply => state::Operation::Apply,
        ProfileOperation::Rollback => state::Operation::Rollback,
    };
    let fingerprint = (!plan.fingerprint.is_empty()).then(|| plan.fingerprint.clone());
    if let Some(fingerprint) = &fingerprint {
        state::write_preview(
            &layout,
            &state::PreviewRecord {
                schema: 1,
                fingerprint: fingerprint.clone(),
                operation,
                request: state::PreviewRequest {
                    revision: (operation == state::Operation::Apply).then(|| plan.revision.clone()),
                },
            },
        )?;
    }
    let shown = Shown {
        operation,
        revision: plan.revision,
        repo_identity: plan.repo_identity,
        fingerprint,
        active_receipt_id: plan.active_receipt_id,
        active_revision: active.map(|installed| installed.receipt.oid),
        targets: plan
            .changes
            .iter()
            .map(|change| Target {
                path: change.path.clone(),
                action: action(&change.before, &change.after),
                requires_approval: change.executable,
            })
            .collect(),
        elements: plan
            .managed_elements
            .into_iter()
            .map(|element| {
                let before = shown_before(plan.operation, &element, &plan.changes);
                let after = shown_after(&plan.restores, &element, &plan.changes);
                Element {
                    action: if plan.conflicts.contains(&element.path) {
                        "conflict"
                    } else {
                        action(before, after)
                    },
                    before: describe(before, &sanitize),
                    after: describe(after, &sanitize),
                    provider: element.provider.as_str(),
                    kind: element.kind.as_str(),
                    skill_id: element.skill_id,
                    path: element.path,
                }
            })
            .collect(),
        conflicts: plan.conflicts,
        unsupported: plan.unsupported,
    };
    Ok(Report::with_warnings(shown, warnings))
}

pub(crate) fn show_preview(ctx: &Ctx, rev: &str) -> Outcome<Shown> {
    show(&home(ctx)?, preview_revision(ctx, rev)?)
}

pub(crate) fn show_rollback(ctx: &Ctx) -> Outcome<Shown> {
    show(&home(ctx)?, preview_rollback(ctx)?)
}

impl WriteHuman for Shown {
    fn write_human(&self, writer: &mut impl Write) -> io::Result<()> {
        let operation = match self.operation {
            state::Operation::Apply => "Restore",
            state::Operation::Rollback => "Roll back",
        };
        writeln!(writer, "{operation} profile revision {}", self.revision)?;
        match &self.active_revision {
            Some(active) => writeln!(writer, "Active revision {active}")?,
            None => writeln!(writer, "No active profile")?,
        }
        for element in &self.elements {
            let skill = element.skill_id.as_deref().unwrap_or_default();
            writeln!(
                writer,
                "{} {} {} {skill} at {:?}",
                element.action,
                element.provider,
                element.kind,
                element.path.as_str()
            )?;
            if element.action != "unchanged" {
                for (marker, value) in [('-', &element.before), ('+', &element.after)] {
                    if let Some(value) = value {
                        value.write_diff(writer, marker)?;
                    }
                }
            }
        }
        for target in &self.targets {
            if target.requires_approval {
                writeln!(
                    writer,
                    "Requires local approval: {:?}",
                    target.path.as_str()
                )?;
            }
        }
        match &self.fingerprint {
            Some(fingerprint) => writeln!(writer, "Fingerprint {fingerprint}"),
            None => writeln!(writer, "No applicable plan"),
        }
    }
}

/// A line with what could drive or disguise the terminal spelled out, and
/// everything else as written.
pub(in crate::action::harness_profile) fn visible(line: &str) -> String {
    let mut shown = String::with_capacity(line.len());
    for c in line.chars() {
        // The bidirectional controls reorder the text around them.
        let bidi = matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        if c.is_control() || bidi {
            shown.extend(c.escape_default());
        } else {
            shown.push(c);
        }
    }
    shown
}

impl Value {
    fn write_diff(&self, writer: &mut impl Write, marker: char) -> io::Result<()> {
        match self {
            Self::Link { target } => writeln!(writer, "{marker} link to {:?}", target.as_str()),
            Self::File {
                size,
                sha256,
                sanitized,
            } => {
                writeln!(writer, "{marker} {size} bytes, SHA-256 {sha256}")?;
                for line in sanitized.iter().flat_map(|text| text.lines()) {
                    writeln!(writer, "{marker} {}", visible(line))?;
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/harness_profile/preview/report.rs"]
mod tests;
