//! The deterministic proposals: a fixed table from a doctor finding code to
//! an origin, a destination and, when the fix is one unique safe edit to a
//! hall or repo file, that edit.
//!
//! | finding code | proposal |
//! | --- | --- |
//! | `context.reference_broken` on an instruction file with one `@import` of the missing file | edit: drop that line (applicable) |
//! | `context.reference_broken` on a memory page | recommendation: fix or remove the citation |
//! | `context.duplicate` | recommendation: keep the canonical source (the unique `derived_from` target), never the generated copy |
//! | `context.size` | recommendation: move detail into a skill |
//! | `context.scope_overlap` | recommendation: merge the files |
//! | `context.data_imperative` | recommendation: standing rules belong in policy, which is never an edit |
//! | `context.unused` | recommendation: remove the server from `ivar.json` (kind `config`) or the skill |
//!
//! Telemetry usage only ranks and words the reason. It never makes an edit.

use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Path, Utf8PathBuf};

use crate::action::Ctx;
use crate::action::context::inspect::{doctor_home, repo_worktrees, scan_for_doctor};
use crate::action::hall::{DoctorInput, GhLookup, doctor_with};
use crate::domain::context::proposal::{
    Destination, Layer, Origin, Proposal, SCHEMA_VERSION, SourceHash, proposal_id, unified_diff,
};
use crate::domain::context::{ContextSource, Scope, SourceClass, SourceId, content_hash};
use crate::domain::finding::Finding;
use crate::error::Failure;
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::memory::db::{ReadOnlyOpen, open_current_read_only};

use super::guard;

pub(super) struct Built {
    pub proposals: Vec<Proposal>,
    pub missing_evidence: Vec<String>,
}

/// The proposals the hall's findings support. Reads only: findings are
/// computed in-process without recording, and no telemetry is imported.
pub(super) fn propose(ctx: &Ctx, layout: &Layout) -> Result<Built, Failure> {
    let input = DoctorInput {
        no_history: true,
        ..DoctorInput::default()
    };
    let findings = doctor_with(ctx, &input, &GhLookup)?.value.findings;
    let mut missing_evidence = Vec::new();
    // The sources the doctor reads.
    let sources: BTreeMap<String, ContextSource> = match scan_for_doctor(ctx, layout, doctor_home())
    {
        Ok(scan) => scan
            .entries
            .into_iter()
            .map(|e| (e.source.id.to_string(), e.source))
            .collect(),
        Err(_) => {
            missing_evidence.push(
                "the context inventory could not be built, so no source ids are named".into(),
            );
            BTreeMap::new()
        }
    };
    let usage = Usage::read(layout);
    if usage.sessions == 0 {
        missing_evidence.push(
            "no usage telemetry is stored; `ivar context report` imports it, optimize never does"
                .into(),
        );
    }
    let ground = Ground {
        layout,
        repos: repo_worktrees(layout, &ctx.cwd).unwrap_or_default(),
        sources,
    };
    let mut proposals: BTreeMap<String, (Proposal, Option<u64>)> = BTreeMap::new();
    for finding in &findings {
        let grounded = ground.from(finding);
        if grounded.is_empty() && finding.code.starts_with("context.") {
            missing_evidence.push(format!(
                "no proposal for {} on {}: {}",
                finding.code,
                finding.subject,
                no_proposal_reason(finding.code)
            ));
        }
        for mut proposal in grounded {
            let loaded = proposal
                .origin
                .source
                .as_deref()
                .and_then(|id| usage.loaded(id));
            proposal.reason = format!(
                "{}; usage: {}",
                proposal.reason,
                usage_note(loaded, usage.sessions)
            );
            proposals.insert(proposal.id.clone(), (proposal, loaded));
        }
    }
    let mut ranked: Vec<(Proposal, Option<u64>)> = proposals.into_values().collect();
    ranked.sort_by(|(a, ua), (b, ub)| {
        b.applicable
            .cmp(&a.applicable)
            .then(ub.cmp(ua))
            .then(a.id.cmp(&b.id))
    });
    Ok(Built {
        proposals: ranked.into_iter().map(|(p, _)| p).collect(),
        missing_evidence,
    })
}

/// A load comes from a session's start snapshot, not from a read of the file.
fn usage_note(loaded: Option<u64>, sessions: u64) -> String {
    match loaded {
        Some(n) => {
            format!("in the start snapshot of {n} of {sessions} imported sessions (inferred)")
        }
        None => "unknown".to_owned(),
    }
}

/// Why a finding became no proposal.
fn no_proposal_reason(code: &str) -> &'static str {
    match code {
        "context.reference_broken"
        | "context.duplicate"
        | "context.size"
        | "context.scope_overlap"
        | "context.data_imperative"
        | "context.unused" => "no hall or repo file, or no listed source, to name",
        _ => "optimize has no rule for this code",
    }
}

/// How many imported sessions loaded each source. Read-only.
struct Usage {
    sessions: u64,
    loads: BTreeMap<String, u64>,
}

impl Usage {
    fn read(layout: &Layout) -> Self {
        let none = Self {
            sessions: 0,
            loads: BTreeMap::new(),
        };
        let path = layout.memory_db();
        if !path.exists() {
            return none;
        }
        let Ok(ReadOnlyOpen::Current(conn)) = open_current_read_only(path.as_std_path()) else {
            return none;
        };
        let key = "harness || '/' || native_session_id";
        let sessions = conn
            .query_row(
                &format!("SELECT COUNT(DISTINCT {key}) FROM context_loads"),
                [],
                |row| row.get::<_, u64>(0),
            )
            .unwrap_or(0);
        let mut loads = BTreeMap::new();
        if let Ok(mut statement) = conn.prepare(&format!(
            "SELECT source_id, COUNT(DISTINCT {key}) FROM context_loads GROUP BY source_id"
        )) && let Ok(rows) = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        {
            loads.extend(rows.flatten());
        }
        Self { sessions, loads }
    }

    fn loaded(&self, id: &str) -> Option<u64> {
        (self.sessions > 0).then(|| self.loads.get(id).copied().unwrap_or(0))
    }
}

struct Ground<'a> {
    layout: &'a Layout,
    /// Repo name and worktree.
    repos: Vec<(String, Utf8PathBuf)>,
    sources: BTreeMap<String, ContextSource>,
}

impl Ground<'_> {
    fn root(&self) -> &Utf8Path {
        self.layout.root()
    }

    /// The hall-relative path of an inventory origin, when it is a file the
    /// hall or one of its repos holds.
    fn resolve(&self, origin: &str) -> Option<String> {
        // A user-level source is in the home, whatever the hall holds at that path.
        let in_home = SourceId::new(SourceClass::External, origin).to_string();
        if origin.contains('@')
            || origin.starts_with("../")
            || origin.contains(' ')
            || self.sources.contains_key(&in_home)
        {
            return None;
        }
        if let Some((name, rest)) = origin.split_once('/')
            && let Some((_, worktree)) = self.repos.iter().find(|(n, _)| n == name)
        {
            let relative = worktree.strip_prefix(self.root()).ok()?;
            return Some(format!("{relative}/{rest}"));
        }
        fs::is_file(&self.root().join(origin))
            .ok()?
            .then(|| origin.to_owned())
    }

    fn read(&self, relative: &str) -> Option<String> {
        fs::read_text(&self.root().join(relative)).ok().flatten()
    }

    fn exists(&self, relative: &str) -> bool {
        fs::exists(&self.root().join(relative)).unwrap_or(false)
    }

    fn source_id(&self, class: SourceClass, origin: &str) -> Option<String> {
        let id = SourceId::new(class, origin).to_string();
        self.sources.contains_key(&id).then_some(id)
    }

    fn from(&self, finding: &Finding) -> Vec<Proposal> {
        let ids: Vec<String> = finding
            .evidence
            .as_ref()
            .map(|e| e.ids.clone())
            .unwrap_or_default();
        let mut evidence = vec![finding.code.to_owned()];
        match finding.code {
            "context.reference_broken" => {
                evidence.extend(ids.iter().take(1).cloned());
                self.reference_broken(finding, ids.first(), evidence)
            }
            "context.duplicate" => self.duplicate(finding, &ids, evidence),
            "context.size" => self.size(finding, evidence),
            "context.scope_overlap" => self.overlap(finding, &ids, evidence),
            "context.data_imperative" => self.imperative(finding, evidence),
            "context.unused" => self.unused(finding, &ids, evidence),
            _ => Vec::new(),
        }
    }

    fn reference_broken(
        &self,
        finding: &Finding,
        target: Option<&String>,
        mut evidence: Vec<String>,
    ) -> Vec<Proposal> {
        let subject = finding.subject.as_str();
        if let Some(page) = subject.strip_prefix("memory:") {
            let path = format!("memory:{page}");
            evidence.push(subject.to_owned());
            return vec![recommendation(
                Origin {
                    path: path.clone(),
                    source: None,
                },
                Destination {
                    path,
                    source: None,
                    kind: "memory".into(),
                    exists: true,
                },
                "a memory page cites something that is gone; fix the citation or remove it",
                evidence,
            )];
        }
        let origin_id = self.source_id(SourceClass::Instruction, subject);
        evidence.extend(origin_id.clone());
        let Some(path) = self.resolve(subject) else {
            return Vec::new();
        };
        let kind = if guard::is_repo_path(&path) {
            "repo_file"
        } else {
            "instruction"
        };
        let origin = Origin {
            path: path.clone(),
            source: origin_id.clone(),
        };
        let destination = Destination {
            path: path.clone(),
            source: origin_id,
            kind: kind.into(),
            exists: true,
        };
        let reason = format!("{subject} imports a file that does not exist");
        let edit = target.and_then(|target| {
            let old = self.read(&path)?;
            let new = drop_import(&old, target)?;
            guard_edit(&path, &old, &new)?;
            Some((unified_diff(&path, Some(&old), &new), old))
        });
        match edit {
            Some((diff, old)) => vec![make(
                origin,
                destination,
                reason,
                evidence,
                Some(diff),
                vec![SourceHash {
                    path,
                    sha256: content_hash(old.as_bytes()),
                }],
            )],
            None => vec![recommendation(
                origin,
                destination,
                &format!(
                    "{reason}, and no single safe edit removes it; create the file or remove the import by hand"
                ),
                evidence,
            )],
        }
    }

    fn duplicate(
        &self,
        finding: &Finding,
        ids: &[String],
        mut evidence: Vec<String>,
    ) -> Vec<Proposal> {
        evidence.extend(ids.iter().cloned());
        let members: Vec<&ContextSource> = ids.iter().filter_map(|i| self.sources.get(i)).collect();
        let canonical: BTreeSet<String> = members
            .iter()
            .filter_map(|s| s.derived_from.as_ref().map(ToString::to_string))
            .collect();
        let unique = match canonical.iter().collect::<Vec<_>>().as_slice() {
            [one] if ids.contains(*one) => self.sources.get(*one),
            _ => None,
        };
        let first = ids.first().and_then(|i| self.sources.get(i));
        let (Some(first_source), true) = (first.or(members.first().copied()), !members.is_empty())
        else {
            return Vec::new();
        };
        let (destination_source, why) = match unique {
            Some(source) => (
                source,
                "the copies derive from one canonical source; keep it, and never edit a generated copy",
            ),
            None => (
                first_source,
                "no unique `derived_from` link names a canonical source, so choose which copy to keep",
            ),
        };
        let copy = members
            .iter()
            .find(|s| s.id != destination_source.id)
            .copied()
            .unwrap_or(first_source);
        vec![recommendation(
            self.origin_of(copy),
            self.destination_of(destination_source),
            &format!("{}; {why}", finding.message),
            evidence,
        )]
    }

    fn size(&self, finding: &Finding, mut evidence: Vec<String>) -> Vec<Proposal> {
        let Some(path) = self.resolve(&finding.subject) else {
            return Vec::new();
        };
        let source = self.source_id(SourceClass::Instruction, &finding.subject);
        evidence.extend(source.clone());
        vec![recommendation(
            Origin { path, source },
            Destination {
                path: ".ivar/skills".into(),
                source: None,
                kind: "skill".into(),
                exists: self.exists(".ivar/skills"),
            },
            &finding.message,
            evidence,
        )]
    }

    fn overlap(
        &self,
        finding: &Finding,
        ids: &[String],
        mut evidence: Vec<String>,
    ) -> Vec<Proposal> {
        evidence.extend(ids.iter().cloned());
        let (Some(first_id), Some(last_id)) = (ids.first(), ids.last()) else {
            return Vec::new();
        };
        let (Some(first), Some(last)) = (self.resolve(first_id), self.resolve(last_id)) else {
            return Vec::new();
        };
        if first == last {
            return Vec::new();
        }
        vec![recommendation(
            Origin {
                path: last,
                source: self.source_id(SourceClass::Instruction, last_id),
            },
            Destination {
                kind: if guard::is_repo_path(&first) {
                    "repo_file"
                } else {
                    "instruction"
                }
                .into(),
                source: self.source_id(SourceClass::Instruction, first_id),
                path: first,
                exists: true,
            },
            &format!("{}; merge what they share into one", finding.message),
            evidence,
        )]
    }

    fn imperative(&self, finding: &Finding, mut evidence: Vec<String>) -> Vec<Proposal> {
        evidence.push(finding.subject.clone());
        let Some(source) = self.sources.get(&finding.subject) else {
            return Vec::new();
        };
        vec![recommendation(
            Origin {
                path: self.path_of(source),
                source: Some(source.id.to_string()),
            },
            Destination {
                path: "HALL.md".into(),
                source: None,
                kind: "policy".into(),
                exists: self.exists("HALL.md"),
            },
            &format!(
                "{}; a standing rule belongs in an `ivar:policy` block, which ivar never edits",
                finding.message
            ),
            evidence,
        )]
    }

    /// An unused server or skill: remove it or narrow where it loads. Always a
    /// recommendation; a hall MCP server lives in `ivar.json`.
    fn unused(
        &self,
        finding: &Finding,
        ids: &[String],
        mut evidence: Vec<String>,
    ) -> Vec<Proposal> {
        evidence.extend(ids.iter().cloned());
        // A hall MCP server is never in `self.sources`: `scan_for_doctor` returns
        // measured files only, and `tool_schema` sources come from
        // `catalog::collect`. Doctor builds its subject from `ivar.json`
        // (`SourceId::new(SourceClass::ToolSchema, &server.name)`), so resolve it
        // by that prefix, before the `self.sources` lookup that skills use.
        let tool_schema = format!("{}:", SourceClass::ToolSchema.as_str());
        if finding.subject.starts_with(&tool_schema) {
            let id = Some(finding.subject.clone());
            return vec![recommendation(
                Origin {
                    path: "ivar.json".into(),
                    source: id.clone(),
                },
                Destination {
                    path: "ivar.json".into(),
                    source: id,
                    kind: "config".into(),
                    exists: self.exists("ivar.json"),
                },
                &format!(
                    "{}; remove the server from `ivar.json`, or deny its tools in a context profile",
                    finding.message
                ),
                evidence,
            )];
        }
        ids.iter()
            .filter_map(|id| self.sources.get(id))
            .map(|source| {
                let mut destination = self.destination_of(source);
                destination.kind = "skill".into();
                let reason = format!(
                    "Remove the unused skill at `{}`, or keep this copy out of this hall's sessions",
                    destination.path
                );
                recommendation(self.origin_of(source), destination, &reason, evidence.clone())
            })
            .collect()
    }

    /// The path a proposal shows for `source`. A file of the home gets `~/`,
    /// so it never reads as a hall file.
    fn path_of(&self, source: &ContextSource) -> String {
        self.resolve(&source.origin).unwrap_or_else(|| {
            let origin = &source.origin;
            let in_home = source.class == SourceClass::External
                && source.scope == Scope::User
                && !["~/", "../", "/"].iter().any(|p| origin.starts_with(p));
            if in_home {
                format!("~/{origin}")
            } else {
                origin.clone()
            }
        })
    }

    fn origin_of(&self, source: &ContextSource) -> Origin {
        Origin {
            path: self.path_of(source),
            source: Some(source.id.to_string()),
        }
    }

    fn destination_of(&self, source: &ContextSource) -> Destination {
        let path = self.path_of(source);
        let kind = match source.class {
            SourceClass::Policy => "policy",
            SourceClass::Skill => "skill",
            SourceClass::Memory => "memory",
            _ if guard::is_repo_path(&path) => "repo_file",
            _ => "instruction",
        };
        Destination {
            exists: source.class == SourceClass::External || self.exists(&path),
            path,
            source: Some(source.id.to_string()),
            kind: kind.into(),
        }
    }
}

/// `Some(())` when the edit may be written to a hall or repo file.
fn guard_edit(path: &str, old: &str, new: &str) -> Option<()> {
    if guard::is_repo_path(path) {
        // A repo file is never written; its edit is shown in a plan draft.
        return Some(());
    }
    if guard::path_refusal(path).is_some() || guard::edit_refusal(path, old, new).is_some() {
        return None;
    }
    Some(())
}

/// `old` without its one line that imports `target`; `None` unless exactly one
/// line does.
fn drop_import(old: &str, target: &str) -> Option<String> {
    let imports = |line: &str| {
        line.trim()
            .strip_prefix('@')
            .is_some_and(|p| !p.contains(char::is_whitespace) && p == target)
    };
    let mut hits = old.split_inclusive('\n').filter(|l| imports(l));
    hits.next()?;
    if hits.next().is_some() {
        return None;
    }
    Some(old.split_inclusive('\n').filter(|l| !imports(l)).collect())
}

fn recommendation(
    origin: Origin,
    destination: Destination,
    reason: &str,
    evidence: Vec<String>,
) -> Proposal {
    make(
        origin,
        destination,
        reason.to_owned(),
        evidence,
        None,
        Vec::new(),
    )
}

/// Build a proposal. A policy destination is never an edit, whatever the
/// caller passed.
fn make(
    origin: Origin,
    destination: Destination,
    reason: String,
    evidence: Vec<String>,
    edit: Option<String>,
    sources: Vec<SourceHash>,
) -> Proposal {
    let editable = destination.kind != "policy" && edit.is_some();
    let edit = edit.filter(|_| editable);
    let sources = if editable { sources } else { Vec::new() };
    Proposal {
        schema_version: SCHEMA_VERSION,
        id: proposal_id(&origin, &destination, edit.as_deref()),
        layer: Layer::Deterministic,
        origin,
        destination,
        reason,
        evidence,
        edit,
        sources,
        applicable: editable,
        created_at: crate::domain::session::rfc3339_now(),
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/context/optimize/build.rs"]
mod tests;
