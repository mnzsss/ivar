//! `ivar context optimize --apply <id>...`.
//!
//! Every proposal is checked, then confirmed, then written, one at a time.
//! Nothing is written for a proposal until every check on it passed; a hall
//! file is copied to `.ivar/context/proposals/backup/<id>/` before it is
//! replaced. A repo file is never written: its proposal becomes a plan draft.

use std::collections::BTreeSet;
use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use crate::action::Ctx;
use crate::action::hall::{DoctorInput, GhLookup, doctor_with};
use crate::domain::context::content_hash;
use crate::domain::context::proposal::{
    FilePatch, Proposal, SCHEMA_VERSION, apply_patch, is_safe_relative, parse_diff,
};
use crate::domain::finding::Severity;
use crate::domain::name::FeatureName;
use crate::error::Failure;
use crate::infra::fs;
use crate::store::context_proposals as store;
use crate::store::layout::Layout;

use super::{OptimizeInput, guard};

#[derive(Debug, Clone, Serialize)]
pub struct Applied {
    pub id: String,
    /// `hall_file` or `plan_draft`.
    pub kind: &'static str,
    /// Hall-relative paths written.
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Refused {
    pub id: String,
    pub code: &'static str,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Failed {
    pub id: String,
    pub reason: String,
    /// Files already replaced when the failure happened.
    pub written: Vec<String>,
}

/// One way back: copy the backup over the file, or remove a file the apply
/// created. Paths are relative to the hall root.
#[derive(Debug, Clone, Serialize)]
pub struct Recovery {
    pub id: String,
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup: Option<String>,
    pub command: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Validation {
    /// `passed`, `failed` or `not_run`.
    pub status: &'static str,
    /// Findings the apply introduced: `code subject`.
    pub new_findings: Vec<String>,
    /// How many findings of the baseline are gone.
    pub resolved: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApplyReport {
    /// Where the recovery commands run from.
    pub run_from: &'static str,
    pub applied: Vec<Applied>,
    pub refused: Vec<Refused>,
    pub failed: Vec<Failed>,
    pub validation: Validation,
    pub recovery: Vec<Recovery>,
}

pub(super) fn run(ctx: &Ctx, layout: &Layout, input: &OptimizeInput) -> ApplyReport {
    let mut report = ApplyReport {
        run_from: "hall root",
        applied: Vec::new(),
        refused: Vec::new(),
        failed: Vec::new(),
        validation: Validation {
            status: "not_run",
            new_findings: Vec::new(),
            resolved: 0,
            detail: None,
        },
        recovery: Vec::new(),
    };
    let mut baseline: Option<BTreeSet<String>> = None;
    let mut ids = BTreeSet::new();
    for id in &input.apply {
        if !ids.insert(id.clone()) {
            continue;
        }
        let planned = match plan(layout, id, input) {
            Ok(planned) => planned,
            Err(refused) => {
                report.refused.push(refused);
                continue;
            }
        };
        if !input.yes && !ctx.confirm.is_interactive() {
            report.refused.push(Refused {
                id: id.clone(),
                code: "optimize.confirmation_required",
                reason: "nobody can be asked: pass `--yes` to apply without a prompt".into(),
            });
            continue;
        }
        if !input.yes {
            let question = format!(
                "Apply proposal {id} ({} -> {})?",
                planned.proposal.origin.path, planned.proposal.destination.path
            );
            match ctx.confirm(&question, planned.proposal.edit.as_deref()) {
                Ok(true) => {}
                Ok(false) => {
                    report.refused.push(Refused {
                        id: id.clone(),
                        code: "optimize.declined",
                        reason: "not approved".into(),
                    });
                    continue;
                }
                Err(failure) => {
                    report.failed.push(Failed {
                        id: id.clone(),
                        reason: format!("the confirmation could not be asked: {}", failure.what),
                        written: Vec::new(),
                    });
                    break;
                }
            }
        }
        if matches!(planned.action, Action::Write(_)) && baseline.is_none() {
            match findings(ctx) {
                Ok(keys) => baseline = Some(keys),
                Err(failure) => {
                    report.refused.push(Refused {
                        id: id.clone(),
                        code: "optimize.validation_unavailable",
                        reason: format!(
                            "the checks to run after the apply cannot run now, so nothing is written: {}",
                            failure.what
                        ),
                    });
                    continue;
                }
            }
        }
        execute(layout, planned, &mut report);
    }
    if let Some(before) = baseline
        && report.applied.iter().any(|a| a.kind == "hall_file")
    {
        report.validation = validate(ctx, &before);
    }
    report
}

enum Action {
    /// Replace or create these hall files.
    Write(Vec<Write>),
    /// Write a plan draft here.
    Draft(Utf8PathBuf, String),
}

struct Write {
    relative: String,
    old: Option<String>,
    new: String,
}

struct Planned {
    proposal: Proposal,
    action: Action,
}

fn refuse(id: &str, code: &'static str, reason: impl Into<String>) -> Refused {
    Refused {
        id: id.to_owned(),
        code,
        reason: reason.into(),
    }
}

/// Every check a proposal must pass before anything is written for it.
fn plan(layout: &Layout, id: &str, input: &OptimizeInput) -> Result<Planned, Refused> {
    if !store::is_valid_id(id) {
        return Err(refuse(id, "optimize.unknown_proposal", "not a proposal id"));
    }
    let proposal = match store::read(layout, id) {
        Ok(Some(proposal)) => proposal,
        Ok(None) => {
            return Err(refuse(
                id,
                "optimize.unknown_proposal",
                "no such proposal; run `ivar context optimize` first",
            ));
        }
        Err(failure) => return Err(refuse(id, "optimize.unreadable", failure.what)),
    };
    if proposal.schema_version != SCHEMA_VERSION || proposal.id != id || !proposal.id_matches() {
        return Err(refuse(
            id,
            "optimize.tampered",
            "the proposal file does not match its id or schema; run `ivar context optimize` again",
        ));
    }
    if proposal.destination.kind == "policy" {
        return Err(refuse(
            id,
            "optimize.policy_destination",
            "policy is never edited by ivar; copy the text into an `ivar:policy` block by hand",
        ));
    }
    let Some(edit) = proposal.edit.as_deref().filter(|_| proposal.applicable) else {
        return Err(refuse(
            id,
            "optimize.not_applicable",
            "this is a recommendation with no edit",
        ));
    };
    let root = layout.root();
    // Staleness first: a changed source blocks the apply.
    let mut texts = Vec::new();
    for source in &proposal.sources {
        if !is_safe_relative(&source.path) {
            return Err(refuse(
                id,
                "optimize.unsafe_path",
                format!("`{}` is not a hall-relative path", source.path),
            ));
        }
        let bytes = fs::read_bytes(&root.join(&source.path)).ok().flatten();
        if bytes.as_deref().map(content_hash).as_deref() != Some(source.sha256.as_str()) {
            return Err(refuse(
                id,
                "optimize.source_changed",
                format!(
                    "`{}` changed since the proposal was made; run `ivar context optimize` again",
                    source.path
                ),
            ));
        }
        texts.push((source.path.clone(), bytes.unwrap_or_default()));
    }
    let destination_now = fs::exists(&root.join(&proposal.destination.path)).unwrap_or(false);
    if !is_safe_relative(&proposal.destination.path)
        || destination_now != proposal.destination.exists
    {
        return Err(refuse(
            id,
            "optimize.source_changed",
            format!(
                "`{}` {} since the proposal was made; run `ivar context optimize` again",
                proposal.destination.path,
                if destination_now {
                    "now exists"
                } else {
                    "no longer exists"
                }
            ),
        ));
    }
    let patches = parse_diff(edit).map_err(|why| refuse(id, "optimize.bad_edit", why))?;
    let repo = proposal.touches_repo() || patches.iter().any(|p| guard::is_repo_path(&p.path));
    if repo {
        return plan_draft(layout, proposal, input);
    }
    let writes = hall_writes(root, &proposal, &patches, &texts)?;
    Ok(Planned {
        proposal,
        action: Action::Write(writes),
    })
}

/// The new content of every hall file the edit replaces or creates, after the
/// ownership, symlink and policy checks.
fn hall_writes(
    root: &Utf8Path,
    proposal: &Proposal,
    patches: &[FilePatch],
    texts: &[(String, Vec<u8>)],
) -> Result<Vec<Write>, Refused> {
    let id = proposal.id.as_str();
    let mut writes = Vec::new();
    for patch in patches {
        let path = patch.path.as_str();
        if let Some(why) = guard::path_refusal(path) {
            return Err(refuse(id, "optimize.not_writable", why));
        }
        if let Some(why) = guard::disk_refusal(root, path) {
            return Err(refuse(id, "optimize.not_writable", why));
        }
        let old = if patch.creates {
            if proposal.destination.exists || path != proposal.destination.path {
                return Err(refuse(
                    id,
                    "optimize.bad_edit",
                    format!("`{path}` is created but the proposal says it exists"),
                ));
            }
            None
        } else {
            let bytes = texts
                .iter()
                .find(|(p, _)| p == path)
                .map(|(_, b)| b.clone())
                .ok_or_else(|| {
                    refuse(
                        id,
                        "optimize.bad_edit",
                        format!("`{path}` is edited but not hashed in `sources`"),
                    )
                })?;
            Some(String::from_utf8(bytes).map_err(|_| {
                refuse(
                    id,
                    "optimize.not_writable",
                    format!("`{path}` is not UTF-8 text"),
                )
            })?)
        };
        let new = apply_patch(old.as_deref().unwrap_or_default(), patch)
            .map_err(|why| refuse(id, "optimize.bad_edit", why))?;
        if let Some(old) = &old
            && let Some(why) = guard::edit_refusal(path, old, &new)
        {
            return Err(refuse(id, "optimize.policy_or_owned", why));
        }
        writes.push(Write {
            relative: path.to_owned(),
            old,
            new,
        });
    }
    Ok(writes)
}

/// A repo file is never written: the proposal becomes a plan draft in an
/// existing feature, and never over an existing file.
fn plan_draft(
    layout: &Layout,
    proposal: Proposal,
    input: &OptimizeInput,
) -> Result<Planned, Refused> {
    let id = proposal.id.clone();
    let Some(name) = input.feature.as_deref() else {
        return Err(refuse(
            &id,
            "optimize.feature_required",
            "the target is a repo file, which ivar never writes; pass `--feature <name>` to write a plan draft in that feature",
        ));
    };
    let feature = FeatureName::new(name)
        .map_err(|e| refuse(&id, "optimize.unknown_feature", e.to_string()))?;
    let dir = layout.plan_dir(&feature);
    if !fs::is_dir(&dir).unwrap_or(false) {
        return Err(refuse(
            &id,
            "optimize.unknown_feature",
            format!("there is no feature `{name}`"),
        ));
    }
    let path = dir.join(format!("context-proposal-{id}.md"));
    if fs::exists(&path).unwrap_or(true) {
        return Err(refuse(
            &id,
            "optimize.draft_exists",
            "a plan draft for this proposal already exists and is never overwritten",
        ));
    }
    let draft = draft_text(&proposal);
    Ok(Planned {
        proposal,
        action: Action::Draft(path, draft),
    })
}

fn draft_text(p: &Proposal) -> String {
    let sources: String = p
        .sources
        .iter()
        .map(|s| format!("- `{}` sha256 `{}`\n", s.path, s.sha256))
        .collect();
    format!(
        "# Context proposal {id}\n\n\
         Drafted by `ivar context optimize`. ivar never writes repo files: review this\n\
         with `ivar-plan` and make the edit in a feature session.\n\n\
         - Origin: `{origin}`\n- Destination: `{destination}` ({kind})\n- Reason: {reason}\n\
         - Evidence: {evidence}\n\n## Sources at proposal time\n\n{sources}\n\
         The edit is stale if any of them changed.\n\n## Edit\n\n```diff\n{edit}```\n",
        id = p.id,
        origin = p.origin.path,
        destination = p.destination.path,
        kind = p.destination.kind,
        reason = p.reason,
        evidence = p.evidence.join(", "),
        edit = p.edit.as_deref().unwrap_or_default(),
    )
}

fn execute(layout: &Layout, planned: Planned, report: &mut ApplyReport) {
    let id = planned.proposal.id.clone();
    let root = layout.root();
    match planned.action {
        Action::Draft(path, text) => match fs::create_new_text(&path, &text) {
            Ok(()) => report.applied.push(Applied {
                id,
                kind: "plan_draft",
                files: vec![
                    path.strip_prefix(root)
                        .map_or_else(|_| path.to_string(), ToString::to_string),
                ],
            }),
            Err(error) => report.failed.push(Failed {
                id,
                reason: format!("the plan draft was not written: {error}"),
                written: Vec::new(),
            }),
        },
        Action::Write(writes) => {
            let mut written = Vec::new();
            for write in &writes {
                let target = root.join(&write.relative);
                let mut recovery = Recovery {
                    id: id.clone(),
                    file: write.relative.clone(),
                    backup: None,
                    command: format!("rm -- {}", quote(&write.relative)),
                };
                if write.old.is_some() {
                    match store::back_up(layout, &id, &write.relative, &target) {
                        Ok(backup) => {
                            let shown = backup
                                .strip_prefix(root)
                                .map_or_else(|_| backup.to_string(), ToString::to_string);
                            recovery.command =
                                format!("cp -p -- {} {}", quote(&shown), quote(&write.relative));
                            recovery.backup = Some(shown);
                        }
                        Err(failure) => {
                            report.failed.push(Failed {
                                id,
                                reason: format!(
                                    "`{}` was not backed up, so it was not replaced: {}",
                                    write.relative, failure.what
                                ),
                                written: written.clone(),
                            });
                            return;
                        }
                    }
                }
                if let Some(parent) = target.parent()
                    && let Err(error) = fs::ensure_dir(parent)
                {
                    report.failed.push(Failed {
                        id,
                        reason: format!("`{}` was not written: {error}", write.relative),
                        written,
                    });
                    return;
                }
                // The same atomic write the other hall-file writers use.
                if let Err(error) = fs::write_atomic(&target, write.new.as_bytes()) {
                    report.failed.push(Failed {
                        id,
                        reason: format!("`{}` was not written: {error}", write.relative),
                        written,
                    });
                    return;
                }
                written.push(write.relative.clone());
                report.recovery.push(recovery);
            }
            report.applied.push(Applied {
                id,
                kind: "hall_file",
                files: written,
            });
        }
    }
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// The findings that matter, as `code subject`: the read-only checks the
/// hall already has (references, skills, generated-file drift) through
/// `doctor`, in-process and without recording. Nothing is regenerated.
fn findings(ctx: &Ctx) -> Result<BTreeSet<String>, Failure> {
    let input = DoctorInput {
        no_history: true,
        ..DoctorInput::default()
    };
    Ok(doctor_with(ctx, &input, &GhLookup)?
        .value
        .findings
        .iter()
        .filter(|f| f.severity != Severity::Info)
        .map(|f| format!("{} {}", f.code, f.subject))
        .collect())
}

fn validate(ctx: &Ctx, before: &BTreeSet<String>) -> Validation {
    match findings(ctx) {
        Err(failure) => Validation {
            status: "failed",
            new_findings: Vec::new(),
            resolved: 0,
            detail: Some(format!(
                "the checks could not run after the apply: {}",
                failure.what
            )),
        },
        Ok(after) => {
            let new_findings: Vec<String> = after.difference(before).cloned().collect();
            Validation {
                status: if new_findings.is_empty() {
                    "passed"
                } else {
                    "failed"
                },
                resolved: before.difference(&after).count(),
                new_findings,
                detail: None,
            }
        }
    }
}

impl ApplyReport {
    pub(super) fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        for a in &self.applied {
            writeln!(w, "applied   {}  {} ({})", a.id, a.files.join(", "), a.kind)?;
        }
        for r in &self.refused {
            writeln!(w, "refused   {}  {} ({})", r.id, r.reason, r.code)?;
        }
        for f in &self.failed {
            writeln!(w, "failed    {}  {}", f.id, f.reason)?;
            if !f.written.is_empty() {
                writeln!(w, "          already replaced: {}", f.written.join(", "))?;
            }
        }
        match self.validation.status {
            "passed" => writeln!(
                w,
                "Validation passed: {} earlier findings resolved, none new.",
                self.validation.resolved
            )?,
            "failed" => {
                writeln!(w, "Validation FAILED after the apply.")?;
                for finding in &self.validation.new_findings {
                    writeln!(w, "  new: {finding}")?;
                }
                if let Some(detail) = &self.validation.detail {
                    writeln!(w, "  {detail}")?;
                }
            }
            _ => writeln!(w, "Validation did not run: no hall file was written.")?,
        }
        if !self.recovery.is_empty() {
            writeln!(w, "To restore, run from the hall root:")?;
            for r in &self.recovery {
                writeln!(w, "  {}", r.command)?;
            }
        }
        let clean =
            self.refused.is_empty() && self.failed.is_empty() && self.validation.status != "failed";
        writeln!(
            w,
            "{} applied, {} refused, {} failed{}.",
            self.applied.len(),
            self.refused.len(),
            self.failed.len(),
            if clean {
                ""
            } else {
                "; not everything was applied cleanly"
            }
        )
    }
}
