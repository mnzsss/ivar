//! `ivar context inspect`: the inventory of what a session in the
//! current target receives, what it costs, and what ivar cannot see.
//!
//! Read-only. Tokens are always a range with the method that made them; bytes
//! are the canonical unit. The report keeps source metadata and measurements.

use std::collections::{HashMap, HashSet};
use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use crate::domain::context::{
    ClassTotal, Entry, Observability, ObservabilityState, Record, SourceClass, SourceId,
    TokenRange, by_class, content_hash, counted_entries,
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
    /// Keep the inventory as a named snapshot in `memory.db`.
    pub save: Option<String>,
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
    pub sources: Vec<SourceRow>,
    /// What ivar cannot see, spelled out.
    pub not_covered: Vec<NotCovered>,
    /// The part of the first request no source explains.
    pub unattributed: &'static str,
    /// What the walk left out, and why.
    pub exclusions: Vec<ExclusionRow>,
    pub partial: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<Finding>,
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
    let (target, repos) = resolve_target(layout, &ctx.cwd)?;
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
pub(super) fn inventory(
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
    /// Lines that read as commands, per source, for sources of any class.
    pub imperative: std::collections::BTreeMap<SourceId, u64>,
    /// Links that resolve outside every allowed root, as shown in an export.
    pub outside_roots: Vec<String>,
    /// Imports of files that do not exist: `(importing file, import)`.
    pub broken_imports: Vec<(String, String)>,
}

/// Walk and measure the hall as `inspect` does, for `ivar doctor`.
pub(crate) fn scan_for_doctor(
    ctx: &Ctx,
    layout: &Layout,
    home: Option<Utf8PathBuf>,
) -> Result<DoctorScan, Failure> {
    let input = InspectInput {
        home,
        hall_only: false,
        ..InspectInput::default()
    };
    let gathered = gather(ctx, layout, &input, DEFAULT_MODEL)?;
    let home = home_of(&input);
    let shown = |path: &str| {
        let path = Utf8Path::new(path);
        if let Ok(rest) = path.strip_prefix(layout.root()) {
            rest.to_string()
        } else if let Some(rest) = home.as_deref().and_then(|h| path.strip_prefix(h).ok()) {
            format!("~/{rest}")
        } else {
            path.to_string()
        }
    };
    let mut imperative = std::collections::BTreeMap::new();
    for item in &gathered.scan.items {
        let lines: u64 = item
            .parts
            .iter()
            .filter(|(part, _)| *part != crate::domain::context::Part::Catalog)
            .map(|(_, text)| crate::domain::context::diagnosis::imperative_lines(text))
            .sum();
        if lines > 0 {
            imperative.insert(item.source.id.clone(), lines);
        }
    }
    let why = |w: scan::Why| {
        gathered
            .scan
            .exclusions
            .iter()
            .filter(move |e| e.why == w)
            .map(|e| shown(&e.path))
            .collect::<Vec<_>>()
    };
    Ok(DoctorScan {
        entries: gathered.measured.iter().map(|(e, _)| e.clone()).collect(),
        imperative,
        outside_roots: why(scan::Why::OutsideRoots),
        broken_imports: gathered
            .scan
            .broken_imports
            .iter()
            .map(|b| (b.origin.clone(), b.target.clone()))
            .collect(),
    })
}

/// Keep an export free of absolute paths and full hashes, or add them all.
fn export(
    target: &mut Target,
    sources: &mut [SourceRow],
    exclusions: &mut [ExclusionRow],
    scan: &Scan,
    home: Option<&Utf8Path>,
    full: bool,
) {
    if full {
        target.path = Some(target.root.clone());
        let paths: HashMap<String, &Utf8PathBuf> = scan
            .items
            .iter()
            .filter_map(|i| Some((i.source.id.to_string(), i.path.as_ref()?)))
            .collect();
        for row in sources {
            row.path = paths.get(&row.id).map(|p| (*p).clone());
        }
        return;
    }
    for row in sources {
        row.version = short(&row.version);
    }
    for row in exclusions {
        let path = Utf8Path::new(&row.path);
        if let Ok(rest) = path.strip_prefix(&target.root) {
            row.path = rest.to_string();
        } else if let Some(rest) = home.and_then(|h| path.strip_prefix(h).ok()) {
            row.path = format!("~/{rest}");
        }
    }
}

/// The 12 characters of a hash an export shows.
pub(super) fn short(hash: &str) -> String {
    hash.chars().take(12).collect()
}

fn add_unknown_catalogs(
    rows: &mut Vec<ClassRow>,
    totals: &mut Totals,
    catalogs: &[catalog::Catalog],
    filter: Option<SourceClass>,
    sample: &TokenRow,
) {
    let unknown = catalogs
        .iter()
        .filter(|catalog| catalog.tokens.is_none())
        .count();
    totals.sources += unknown;
    if unknown == 0 || filter.is_some_and(|class| class != SourceClass::ToolSchema) {
        return;
    }
    let class = SourceClass::ToolSchema.as_str();
    if let Some(row) = rows.iter_mut().find(|row| row.class == class) {
        row.sources += unknown;
        row.unknown_sources = unknown;
    } else {
        let zero = row_of(TokenRange::ZERO, sample);
        rows.push(ClassRow {
            class,
            sources: unknown,
            bytes: 0,
            tokens: zero.clone(),
            on_demand: Weight {
                bytes: 0,
                tokens: zero,
            },
            unknown_sources: unknown,
        });
    }
}

fn catalog_record(catalog: &catalog::Catalog) -> Option<Record> {
    let entry = catalog_entry(catalog)?;
    Some(Record {
        id: entry.source.id.to_string(),
        part: entry.part.as_str().to_owned(),
        class: entry.source.class.as_str().to_owned(),
        scope: entry.source.scope.to_string(),
        hash: entry.source.version,
        bytes: entry.bytes,
        tokens: entry.tokens,
        basis: catalog.tokens.as_ref()?.basis.key(),
        counted: true,
    })
}

fn parse_class(name: Option<&str>) -> Result<Option<SourceClass>, Failure> {
    name.map(|name| {
        SourceClass::ALL
            .into_iter()
            .find(|class| class.as_str() == name)
            .ok_or_else(|| {
                Failure::blocked(
                    "context.unknown_class",
                    format!("`{name}` is not a context class"),
                )
            })
    })
    .transpose()
}

/// Build the report. The hall and the repos are never touched; only `--save`
/// writes, and only to `memory.db`.
pub fn inspect(ctx: &Ctx, input: &InspectInput) -> Outcome<InspectReport> {
    inspect_with(ctx, input, catalog::connect).map_err(safe_config_error)
}

fn safe_config_error(mut failure: Failure) -> Failure {
    // Config diagnostics can contain source excerpts or the rejected MCP URL.
    if matches!(
        failure.code,
        "json.parse_failed"
            | "store.schema_mismatch"
            | "manifest.invalid_mcp_definition"
            | "manifest.invalid_mcp_type"
            | "graph.session_error"
    ) {
        "Could not read the hall configuration in ivar.json.".clone_into(&mut failure.what);
        failure.actual = None;
        failure.details = None;
        failure.source = None;
        failure.fix_actions.clear();
    }
    failure
}

pub(super) fn inspect_with(
    ctx: &Ctx,
    input: &InspectInput,
    connect: catalog::Connect,
) -> Outcome<InspectReport> {
    let layout = discover_hall(ctx)?;
    let providers = capabilities::inventory_providers(ctx, &layout)?;
    let class_filter = parse_class(input.class.as_deref())?;
    let model = input
        .model
        .clone()
        .unwrap_or_else(|| DEFAULT_MODEL.to_owned());
    let Gathered {
        mut target,
        scan,
        measured,
    } = gather(ctx, &layout, input, &model)?;
    let catalogs = catalog::collect(&layout, &model, input.live_mcp, connect)?;
    if let Some(name) = input.save.as_deref() {
        let mut records = records(&scan, &measured);
        records.extend(catalogs.iter().filter_map(catalog_record));
        snapshot::save_named(&layout, name, &model, &records)?;
    }
    let entries: Vec<Entry> = measured
        .iter()
        .map(|(e, _)| e.clone())
        .chain(catalogs.iter().filter_map(catalog_entry))
        .collect();
    let counted_ids: HashSet<_> = counted_entries(&entries)
        .iter()
        .map(|e| e.source.id.clone())
        .collect();

    let sample = measured.first().map_or_else(
        || token_row(&tokenize::estimate(&model, "")),
        |(_, t)| token_row(t),
    );
    let (mut by_class_rows, mut totals) = class_rows(&entries, class_filter, &sample);
    add_unknown_catalogs(
        &mut by_class_rows,
        &mut totals,
        &catalogs,
        class_filter,
        &sample,
    );
    let mut sources = source_rows(&measured, class_filter, &counted_ids);
    if class_filter.is_none_or(|class| class == SourceClass::ToolSchema) {
        sources.extend(catalogs.iter().map(catalog_row));
        sources.sort_by(source_order);
    }
    let findings: Vec<_> = catalogs
        .into_iter()
        .filter_map(|catalog| catalog.finding)
        .collect();

    let mut exclusions: Vec<ExclusionRow> = scan
        .exclusions
        .iter()
        .map(|e| ExclusionRow {
            path: e.path.clone(),
            why: e.why.as_str(),
        })
        .collect();
    export(
        &mut target,
        &mut sources,
        &mut exclusions,
        &scan,
        home_of(input).as_deref(),
        input.full,
    );
    let warnings = input.full.then(|| {
        Warning::new(
            "context.full_export",
            "export",
            "holds absolute paths: check it before you share it",
        )
    });
    let report = InspectReport {
        schema: SCHEMA,
        target,
        model,
        capabilities: providers
            .into_iter()
            .flat_map(capabilities::for_provider)
            .collect(),
        totals,
        by_class: by_class_rows,
        sources,
        not_covered: NOT_COVERED.to_vec(),
        unattributed: "unknown",
        partial: !exclusions.is_empty() || !findings.is_empty(),
        findings,
        exclusions,
        detail: input.detail || class_filter.is_some(),
    };
    Ok(Report::with_warnings(
        report,
        warnings.into_iter().collect(),
    ))
}

fn range(t: &TokenRow) -> String {
    if t.min == t.max {
        format!("{} tokens ({})", t.min, t.method)
    } else {
        format!("{}-{} tokens ({}; {})", t.min, t.max, t.method, t.encoder)
    }
}

impl WriteHuman for InspectReport {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        match self.target.name.as_deref() {
            Some(name) => writeln!(
                w,
                "Context for {} {name} in the hall at {}",
                self.target.kind, self.target.root
            )?,
            None => writeln!(w, "Context for the hall at {}", self.target.root)?,
        }
        for capability in &self.capabilities {
            capability.write_human(w)?;
        }
        writeln!(
            w,
            "Model {}: {} sources, {} bytes up front, {}. Factors v{}.",
            self.model,
            self.totals.sources,
            self.totals.bytes,
            range(&self.totals.tokens),
            self.totals.tokens.factors_version
        )?;
        writeln!(
            w,
            "Loaded on use: {} bytes, {}.",
            self.totals.on_demand.bytes,
            range(&self.totals.on_demand.tokens)
        )?;
        writeln!(w)?;
        let mut table =
            crate::infra::table::new(&["CLASS", "SOURCES", "BYTES", "TOKENS", "ON USE (BYTES)"]);
        for row in &self.by_class {
            table.add_row(vec![
                row.class.to_owned(),
                row.sources.to_string(),
                if row.unknown_sources == row.sources {
                    "unknown".to_owned()
                } else {
                    row.bytes.to_string()
                },
                match row.unknown_sources {
                    0 => range(&row.tokens),
                    n if n == row.sources => "unknown".to_owned(),
                    n => format!("{} + {n} unknown", range(&row.tokens)),
                },
                row.on_demand.bytes.to_string(),
            ]);
        }
        crate::infra::table::write(w, &table)?;
        if self.detail && !self.sources.is_empty() {
            writeln!(w)?;
            let mut table =
                crate::infra::table::new(&["SOURCE", "PART", "BYTES", "TOKENS", "NOTE"]);
            for s in &self.sources {
                let note = match (&s.derived_from, s.counted) {
                    (Some(from), false) => format!("copy of {from}"),
                    _ => s.observability.clone(),
                };
                table.add_row(vec![
                    s.id.clone(),
                    s.part.to_owned(),
                    s.bytes
                        .map_or_else(|| "unknown".to_owned(), |n| n.to_string()),
                    s.tokens
                        .as_ref()
                        .map_or_else(|| "unknown".to_owned(), range),
                    note,
                ]);
            }
            crate::infra::table::write(w, &table)?;
        }
        writeln!(w)?;
        writeln!(w, "Not covered:")?;
        for n in &self.not_covered {
            writeln!(w, "  {}: {}", n.name, n.status)?;
        }
        writeln!(w, "Unattributed: {}", self.unattributed)?;
        for finding in &self.findings {
            writeln!(
                w,
                "  {} ({}): {}",
                finding.code, finding.subject, finding.message
            )?;
        }
        if !self.exclusions.is_empty() {
            writeln!(w, "Partial result. Left out:")?;
            for e in &self.exclusions {
                writeln!(w, "  {} ({})", e.path, e.why)?;
            }
        }
        Ok(())
    }
}

/// Inventory access for the MCP tool. Listing stubs skips tokenization, and
/// opening a stub measures only that source.
pub(crate) fn deferred_sources(
    ctx: &Ctx,
    layout: &Layout,
    requested: Option<&str>,
) -> Result<DeferredSources, Failure> {
    let (_, mut scan) = scan_target(ctx, layout, &InspectInput::default())?;
    let catalogs = catalog::collect(layout, DEFAULT_MODEL, false, catalog::connect)?;
    let sources: Vec<_> = scan
        .items
        .iter()
        .map(|item| &item.source)
        .chain(catalogs.iter().map(|catalog| &catalog.source))
        .cloned()
        .collect();
    let Some(requested) = requested else {
        return Ok(DeferredSources::Stubs(sources));
    };
    let counted_ids = crate::domain::context::source::counted(&sources)
        .into_iter()
        .map(|source| source.id.clone())
        .collect();
    scan.items
        .retain(|item| item.source.id.as_str() == requested);
    let measured = measure(
        &scan.items,
        DEFAULT_MODEL,
        &known_tokens(layout, DEFAULT_MODEL),
    );
    let mut rows = source_rows(&measured, None, &counted_ids);
    rows.extend(
        catalogs
            .iter()
            .filter(|catalog| catalog.source.id.as_str() == requested)
            .map(catalog_row),
    );
    for row in &mut rows {
        row.version = short(&row.version);
    }
    Ok(DeferredSources::Evidence(rows))
}

#[derive(Debug)]
pub(crate) enum DeferredSources {
    Stubs(Vec<crate::domain::context::ContextSource>),
    Evidence(Vec<SourceRow>),
}
