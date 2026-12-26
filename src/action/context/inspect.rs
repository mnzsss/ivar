//! `ivar context inspect`: the inventory of what a session in the
//! current target receives, what it costs, and what ivar cannot see.
//!
//! Read-only. Tokens are always a range with the method that made them; bytes
//! are the canonical unit. The report keeps source metadata and measurements.

use std::collections::{HashMap, HashSet};
use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use crate::domain::context::similarity::{Lines, lines_of};
use crate::domain::context::tool_filter;
use crate::domain::context::{
    ClassTotal, Entry, Observability, ObservabilityState, Record, SourceClass, SourceId,
    TokenRange, by_class, by_repo, content_hash, counted_entries,
};
use crate::domain::finding::Finding;
use crate::domain::session::{epoch_secs_from_rfc3339, rfc3339_now};
use crate::error::{Failure, Outcome, Report, Warning, WriteHuman};
use crate::infra::tokenize::{self, Tokens};
use crate::store::layout::Layout;
use crate::store::memory::context as store;
use crate::store::memory::db::{ReadOnlyOpen, open_current_read_only};

use super::capabilities::{self, ContextCapabilities};
use super::catalog;
use super::scan::{self, Scan};
use super::snapshot;
use super::task_records::{add_includes, feature_roots, split_name};
use crate::action::graph::session::{SessionView, resolve_session_view};
use crate::action::memory::brief::brief_for;
use crate::action::{Ctx, discover_hall};

/// The schema name of `--json`.
pub const SCHEMA: &str = "ivar.context.inspect/1";
/// The model tokens are counted for unless `--model` names another.
pub const DEFAULT_MODEL: &str = "claude";

#[derive(Debug, Clone, Default)]
pub struct InspectInput {
    /// Show every source, not only the class totals.
    pub detail: bool,
    /// Show only this class, with its sources.
    pub class: Option<String>,
    /// The model to count tokens for.
    pub model: Option<String>,
    /// The user's home, for user-level skills and plugins. `None` reads `HOME`.
    pub home: Option<Utf8PathBuf>,
    /// Keep the inventory as a named snapshot in `memory.db`. A task's
    /// `agent:<feature>/<task>` name also reads that feature's worktrees,
    /// not the working directory's.
    pub save: Option<String>,
    /// Task context ids to record with a `agent:<feature>/<task>` snapshot.
    pub include: Vec<String>,
    /// Explicitly connect to hall MCP servers to measure their catalogs.
    pub live_mcp: bool,
    /// Add absolute paths and full hashes to the export.
    pub full: bool,
    /// Leave out user-level skills and plugins: the cheap, hermetic view
    /// `ivar status` summarises.
    pub hall_only: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct InspectReport {
    pub schema: &'static str,
    /// Where the inventory was resolved from.
    pub target: Target,
    pub model: String,
    pub capabilities: Vec<ContextCapabilities>,
    pub totals: Totals,
    pub by_class: Vec<ClassRow>,
    /// What each repo's sources weigh. Absent when no repo has one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub by_repo: Vec<RepoRow>,
    pub sources: Vec<SourceRow>,
    /// How each inventoried skill may appear in each provider's selector.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub selection: Vec<super::selection::SelectionRow>,
    /// What ivar cannot see, spelled out.
    pub not_covered: Vec<NotCovered>,
    /// The part of the first request no source explains.
    pub unattributed: &'static str,
    /// What the walk left out, and why.
    pub exclusions: Vec<ExclusionRow>,
    pub partial: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<Finding>,
    /// Tool filters the user may accept, from measured schema bytes. ivar
    /// applies none of them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub suggestions: Vec<tool_filter::Suggestion>,
    /// Whether the human view lists every source. `--json` always does.
    #[serde(skip)]
    pub detail: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Target {
    pub kind: &'static str,
    pub name: Option<String>,
    /// Exported only with `--full`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<Utf8PathBuf>,
    #[serde(skip)]
    pub root: Utf8PathBuf,
}

#[derive(Debug, Clone, Serialize)]
pub struct Totals {
    pub sources: usize,
    /// Loaded when the session starts.
    pub bytes: u64,
    pub tokens: TokenRow,
    /// Loaded only on use.
    pub on_demand: Weight,
}

#[derive(Debug, Clone, Serialize)]
pub struct Weight {
    pub bytes: u64,
    pub tokens: TokenRow,
}

#[derive(Debug, Clone, Serialize)]
pub struct TokenRow {
    pub min: u64,
    pub max: u64,
    pub method: &'static str,
    pub encoder: &'static str,
    pub factors_version: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClassRow {
    pub class: &'static str,
    pub sources: usize,
    pub bytes: u64,
    pub tokens: TokenRow,
    pub on_demand: Weight,
    /// Sources whose cost is excluded from the measured subtotal.
    #[serde(skip_serializing_if = "is_zero")]
    pub unknown_sources: usize,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceRow {
    pub id: String,
    pub class: &'static str,
    pub origin: String,
    pub scope: String,
    pub part: &'static str,
    pub bytes: Option<u64>,
    pub tokens: Option<TokenRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp: Option<catalog::Evidence>,
    pub observability: String,
    pub derived_from: Option<String>,
    /// The source of another scope that is this same file, for the human view.
    #[serde(skip)]
    pub same_file_as: Option<String>,
    /// False for a copy whose canonical source is also listed.
    pub counted: bool,
    /// 12 hex characters; all 64 with `--full`.
    pub version: String,
    /// The file on disk, only with `--full`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<Utf8PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NotCovered {
    pub name: &'static str,
    pub status: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExclusionRow {
    pub path: String,
    pub why: &'static str,
}

/// The harness overhead no file explains.
const NOT_COVERED: [NotCovered; 2] = [
    NotCovered {
        name: "harness system prompt",
        status: "unknown",
    },
    NotCovered {
        name: "native tools",
        status: "unknown",
    },
];

fn token_row(t: &Tokens) -> TokenRow {
    TokenRow {
        min: t.min,
        max: t.max,
        method: t.basis.method.as_str(),
        encoder: t.basis.encoder.name(),
        factors_version: t.basis.factors_version,
    }
}

fn row_of(range: TokenRange, like: &TokenRow) -> TokenRow {
    TokenRow {
        min: range.min,
        max: range.max,
        method: like.method,
        encoder: like.encoder,
        factors_version: like.factors_version,
    }
}

/// The worktree of each repo the working directory's session sees.
pub(crate) fn repo_worktrees(
    layout: &Layout,
    cwd: &Utf8Path,
) -> Result<Vec<(String, Utf8PathBuf)>, Failure> {
    resolve_target(layout, cwd).map(|(_, repos)| repos)
}

/// The session the working directory belongs to, resolved as the graph and the
/// guard do, and the worktree of each repo that session sees.
fn resolve_target(
    layout: &Layout,
    cwd: &Utf8Path,
) -> Result<(Target, Vec<(String, Utf8PathBuf)>), Failure> {
    let root = layout.root();
    let (kind, name, repos) = match resolve_session_view(layout, cwd)? {
        SessionView::FeatureSession {
            feature_name,
            repos,
            ..
        } => ("feature", Some(feature_name), repos),
        SessionView::Base { repos } => {
            let rel = cwd.strip_prefix(root).ok();
            let parts: Vec<&str> = rel.map(|r| r.iter().collect()).unwrap_or_default();
            match parts.as_slice() {
                [".ivar", "repos", repo, ..] => ("repo", Some((*repo).to_owned()), repos),
                _ => ("hall", None, repos),
            }
        }
    };
    let target = Target {
        kind,
        name,
        path: None,
        root: root.to_owned(),
    };
    let repos = repos
        .into_iter()
        .map(|r| (r.repo_name, r.worktree_path))
        .collect();
    Ok((target, repos))
}

/// The home `ivar doctor` and `optimize` read. Unit tests must not walk the
/// developer's.
pub(crate) fn doctor_home() -> Option<Utf8PathBuf> {
    if cfg!(test) {
        None
    } else {
        std::env::var("HOME").ok().map(Utf8PathBuf::from)
    }
}

fn home_of(input: &InspectInput) -> Option<Utf8PathBuf> {
    if input.hall_only {
        return None;
    }
    input
        .home
        .clone()
        .or_else(|| std::env::var("HOME").ok().map(Utf8PathBuf::from))
}

/// The counts earlier snapshots stored for this model, so unchanged content is
/// not tokenized again. Empty when there is no current database to read.
fn known_tokens(layout: &Layout, model: &str) -> HashMap<String, TokenRange> {
    let path = layout.memory_db();
    if !path.exists() {
        return HashMap::new();
    }
    let Ok(ReadOnlyOpen::Current(conn)) = open_current_read_only(path.as_std_path()) else {
        return HashMap::new();
    };
    store::known_tokens(&conn, &tokenize::plan(model).basis.key()).unwrap_or_default()
}

/// Measure everything the walk found.
fn measure(
    items: &[scan::Item],
    model: &str,
    known: &HashMap<String, TokenRange>,
) -> Vec<(Entry, Tokens)> {
    let plan = tokenize::plan(model);
    let mut out = Vec::new();
    for item in items {
        for (part, text) in &item.parts {
            let tokens = match known.get(&content_hash(text.as_bytes())) {
                Some(range) => plan.with_range(range.min, range.max, text),
                None => plan.count(text),
            };
            let entry = Entry {
                source: item.source.clone(),
                part: *part,
                bytes: text.len() as u64,
                tokens: TokenRange {
                    min: tokens.min,
                    max: tokens.max,
                },
            };
            out.push((entry, tokens));
        }
    }
    out
}

fn observability_text(state: &ObservabilityState) -> String {
    match state {
        ObservabilityState::Known(Observability::Exact) => "exact".to_owned(),
        ObservabilityState::Known(Observability::Reported) => "reported".to_owned(),
        ObservabilityState::Known(Observability::Inferred) => "inferred".to_owned(),
        ObservabilityState::Unknown { reason } => format!("unknown ({reason})"),
    }
}

/// The class totals (filtered to `only`) and the totals over every class.
fn class_rows(
    entries: &[Entry],
    only: Option<SourceClass>,
    sample: &TokenRow,
) -> (Vec<ClassRow>, Totals) {
    let totals_by_class: Vec<ClassTotal> = by_class(entries);
    let rows = totals_by_class
        .iter()
        .filter(|t| only.is_none_or(|c| c == t.class))
        .map(|t| ClassRow {
            class: t.class.as_str(),
            sources: t.sources,
            bytes: t.bytes,
            tokens: row_of(t.tokens, sample),
            unknown_sources: 0,
            on_demand: Weight {
                bytes: t.on_demand_bytes,
                tokens: row_of(t.on_demand_tokens, sample),
            },
        })
        .collect();
    let all = totals_by_class
        .iter()
        .fold(TokenRange::ZERO, |acc, t| acc.plus(t.tokens));
    let totals = Totals {
        sources: totals_by_class.iter().map(|t| t.sources).sum(),
        bytes: totals_by_class.iter().map(|t| t.bytes).sum(),
        tokens: row_of(all, sample),
        on_demand: Weight {
            bytes: totals_by_class.iter().map(|t| t.on_demand_bytes).sum(),
            tokens: row_of(
                totals_by_class
                    .iter()
                    .fold(TokenRange::ZERO, |acc, t| acc.plus(t.on_demand_tokens)),
                sample,
            ),
        },
    };
    (rows, totals)
}

/// What a snapshot keeps of each measured part. `measured` follows the order of
/// the scan's parts.
fn records(scan: &Scan, measured: &[(Entry, Tokens)]) -> Vec<Record> {
    let entries: Vec<Entry> = measured.iter().map(|(e, _)| e.clone()).collect();
    let counted: HashSet<SourceId> = counted_entries(&entries)
        .iter()
        .map(|e| e.source.id.clone())
        .collect();
    let texts = scan.items.iter().flat_map(|item| &item.parts);
    measured
        .iter()
        .zip(texts)
        .map(|((e, t), (_, text))| Record {
            id: e.source.id.to_string(),
            part: e.part.as_str().to_owned(),
            class: e.source.class.as_str().to_owned(),
            scope: e.source.scope.to_string(),
            hash: content_hash(text.as_bytes()),
            bytes: e.bytes,
            tokens: e.tokens,
            basis: t.basis.key(),
            counted: counted.contains(&e.source.id),
        })
        .collect()
}

/// One row per measured part, heaviest first.
fn source_rows(
    measured: &[(Entry, Tokens)],
    only: Option<SourceClass>,
    counted_ids: &HashSet<SourceId>,
) -> Vec<SourceRow> {
    let mut rows: Vec<SourceRow> = measured
        .iter()
        .filter(|(e, _)| only.is_none_or(|c| c == e.source.class))
        .map(|(e, t)| SourceRow {
            id: e.source.id.to_string(),
            class: e.source.class.as_str(),
            origin: e.source.origin.clone(),
            scope: e.source.scope.to_string(),
            part: e.part.as_str(),
            bytes: Some(e.bytes),
            tokens: Some(token_row(t)),
            mcp: None,
            observability: observability_text(&e.source.observability),
            derived_from: e.source.derived_from.as_ref().map(ToString::to_string),
            same_file_as: e.source.same_file_as.as_ref().map(ToString::to_string),
            counted: counted_ids.contains(&e.source.id),
            version: e.source.version.clone(),
            path: None,
        })
        .collect();
    rows.sort_by(source_order);
    rows
}

fn source_order(a: &SourceRow, b: &SourceRow) -> std::cmp::Ordering {
    let max = |row: &SourceRow| row.tokens.as_ref().map(|t| t.max);
    max(b).cmp(&max(a)).then_with(|| a.id.cmp(&b.id))
}

fn catalog_row(catalog: &catalog::Catalog) -> SourceRow {
    let source = &catalog.source;
    SourceRow {
        id: source.id.to_string(),
        class: source.class.as_str(),
        origin: source.origin.clone(),
        scope: source.scope.to_string(),
        part: "whole",
        bytes: catalog.tokens.as_ref().map(|t| t.bytes),
        tokens: catalog.tokens.as_ref().map(token_row),
        mcp: Some(catalog.evidence.clone()),
        observability: observability_text(&source.observability),
        derived_from: None,
        same_file_as: None,
        counted: catalog.tokens.is_some(),
        version: source.version.clone(),
        path: None,
    }
}

fn catalog_entry(catalog: &catalog::Catalog) -> Option<Entry> {
    let tokens = catalog.tokens.as_ref()?;
    Some(Entry {
        source: catalog.source.clone(),
        part: crate::domain::context::Part::Whole,
        bytes: tokens.bytes,
        tokens: TokenRange {
            min: tokens.min,
            max: tokens.max,
        },
    })
}

/// The target, what the walk found and its cost.
struct Gathered {
    target: Target,
    scan: Scan,
    measured: Vec<(Entry, Tokens)>,
}

fn scan_target(
    ctx: &Ctx,
    layout: &Layout,
    input: &InspectInput,
) -> Result<(Target, Scan), Failure> {
    let (mut target, mut repos) = resolve_target(layout, &ctx.cwd)?;
    if let Some((feature, _)) = input.save.as_deref().and_then(split_name) {
        let roots = feature_roots(layout, feature)?;
        if !roots.is_empty() {
            (target.kind, target.name) = ("feature", Some(feature.to_owned()));
            repos = roots.into_iter().collect();
        }
    }
    let home = home_of(input);
    let mut scan = scan::walk(layout, &repos, home.as_deref());
    scan.push_brief(brief_for(
        &ctx.cwd,
        Some(layout.root().as_str()),
        std::env::var("IVAR_SESSION_ID").ok().as_deref(),
        None,
        epoch_secs_from_rfc3339(&rfc3339_now()).unwrap_or_default(),
    ));
    Ok((target, scan))
}

fn gather(
    ctx: &Ctx,
    layout: &Layout,
    input: &InspectInput,
    model: &str,
) -> Result<Gathered, Failure> {
    let (target, scan) = scan_target(ctx, layout, input)?;
    let measured = measure(&scan.items, model, &known_tokens(layout, model));
    Ok(Gathered {
        target,
        scan,
        measured,
    })
}

/// The inventory of the target, as a snapshot keeps it.
pub(crate) fn inventory(
    ctx: &Ctx,
    layout: &Layout,
    input: &InspectInput,
    model: &str,
) -> Result<Vec<Record>, Failure> {
    let gathered = gather(ctx, layout, input, model)?;
    Ok(records(&gathered.scan, &gathered.measured))
}

/// What `ivar doctor` needs from the walk: measured parts, and the facts the
/// inventory report does not show.
#[derive(Debug)]
pub(crate) struct DoctorScan {
    pub entries: Vec<Entry>,
    pub skill_locations: HashMap<SourceId, SkillLocation>,
    /// Skills a `SessionStart` hook names, used by construction.
    pub hook_injected: HashSet<SourceId>,
    /// Lines that read as commands, per source, for sources of any class.
    pub imperative: std::collections::BTreeMap<SourceId, u64>,
    /// The hashed lines of each source, to find files that almost match.
    pub lines: std::collections::BTreeMap<SourceId, Lines>,
    /// Links that resolve outside every allowed root, as shown in an export.
    pub outside_roots: Vec<String>,
    /// Imports of files that do not exist: `(importing file, import)`.
    pub broken_imports: Vec<(String, String)>,
}

#[derive(Debug)]
pub(crate) struct SkillLocation {
    pub path: Utf8PathBuf,
    pub name: Option<String>,
    pub description: Option<String>,
    pub qualified_name: Option<String>,
    /// `mcp__` tool patterns the skill's `uses` front matter declares.
    pub uses: Vec<String>,
}

// Walk and measure the hall as `inspect` does, for `ivar doctor`.

include!("inspect_scan.rs");
include!("inspect_repos.rs");
