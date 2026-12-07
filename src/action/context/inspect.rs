//! `ivar context inspect`: the static inventory of what a session in the
//! current target receives, what it costs, and what ivar cannot see.
//!
//! Read-only. Tokens are always a range with the method that made them; bytes
//! are the canonical unit. Nothing about the content is kept: the report holds
//! ids, hashes, sizes and counts.

use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use crate::domain::context::{
    ClassTotal, Entry, Observability, ObservabilityState, SourceClass, SourceId, TokenRange,
    by_class, counted_entries,
};
use crate::domain::session::{epoch_secs_from_rfc3339, rfc3339_now};
use crate::error::{Failure, Outcome, Report, WriteHuman};
use crate::infra::tokenize::{self, Tokens};
use crate::store::layout::Layout;

use super::scan::{self, Scan};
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
    /// Whether the human view lists every source. `--json` always does.
    #[serde(skip)]
    pub detail: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Target {
    pub kind: &'static str,
    pub name: Option<String>,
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
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceRow {
    pub id: String,
    pub class: &'static str,
    pub origin: String,
    pub scope: String,
    pub part: &'static str,
    pub bytes: u64,
    pub tokens: TokenRow,
    pub observability: String,
    pub derived_from: Option<String>,
    /// False for a copy whose canonical source is also listed.
    pub counted: bool,
    pub version: String,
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

/// Measure everything the walk found.
fn measure(scan: &Scan, model: &str) -> Vec<(Entry, Tokens)> {
    let mut out = Vec::new();
    for item in &scan.items {
        for (part, text) in &item.parts {
            let tokens = tokenize::estimate(model, text);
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

/// One row per measured part, heaviest first.
fn source_rows(
    measured: &[(Entry, Tokens)],
    only: Option<SourceClass>,
    counted_ids: &std::collections::HashSet<SourceId>,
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
            bytes: e.bytes,
            tokens: token_row(t),
            observability: observability_text(&e.source.observability),
            derived_from: e.source.derived_from.as_ref().map(ToString::to_string),
            counted: counted_ids.contains(&e.source.id),
            version: e.source.version.clone(),
        })
        .collect();
    rows.sort_by(|a, b| {
        b.tokens
            .max
            .cmp(&a.tokens.max)
            .then_with(|| a.id.cmp(&b.id))
    });
    rows
}

/// Build the report. Read-only: the hall and the repos are never touched.
pub fn inspect(ctx: &Ctx, input: &InspectInput) -> Outcome<InspectReport> {
    let layout = discover_hall(ctx)?;
    let class_filter = match input.class.as_deref() {
        None => None,
        Some(name) => Some(
            SourceClass::ALL
                .into_iter()
                .find(|c| c.as_str() == name)
                .ok_or_else(|| {
                    Failure::blocked(
                        "context.unknown_class",
                        format!("`{name}` is not a context class"),
                    )
                })?,
        ),
    };
    let model = input
        .model
        .clone()
        .unwrap_or_else(|| DEFAULT_MODEL.to_owned());
    let (target, repos) = resolve_target(&layout, &ctx.cwd)?;
    let home = home_of(input);
    let mut scan = scan::walk(&layout, &repos, home.as_deref());
    scan.push_brief(brief_for(
        &ctx.cwd,
        Some(layout.root().as_str()),
        std::env::var("IVAR_SESSION_ID").ok().as_deref(),
        None,
        epoch_secs_from_rfc3339(&rfc3339_now()).unwrap_or_default(),
    ));
    let measured = measure(&scan, &model);
    let entries: Vec<Entry> = measured.iter().map(|(e, _)| e.clone()).collect();
    let counted_ids: std::collections::HashSet<_> = counted_entries(&entries)
        .iter()
        .map(|e| e.source.id.clone())
        .collect();

    let sample = measured.first().map_or_else(
        || token_row(&tokenize::estimate(&model, "")),
        |(_, t)| token_row(t),
    );
    let (by_class_rows, totals) = class_rows(&entries, class_filter, &sample);
    let sources = source_rows(&measured, class_filter, &counted_ids);

    let exclusions: Vec<ExclusionRow> = scan
        .exclusions
        .iter()
        .map(|e| ExclusionRow {
            path: e.path.clone(),
            why: e.why.as_str(),
        })
        .collect();
    Ok(Report::new(InspectReport {
        schema: SCHEMA,
        target,
        model,
        totals,
        by_class: by_class_rows,
        sources,
        not_covered: NOT_COVERED.to_vec(),
        unattributed: "unknown",
        partial: !exclusions.is_empty(),
        exclusions,
        detail: input.detail || class_filter.is_some(),
    }))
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
                row.bytes.to_string(),
                range(&row.tokens),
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
                    s.bytes.to_string(),
                    range(&s.tokens),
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
        if !self.exclusions.is_empty() {
            writeln!(w, "Partial result. Left out:")?;
            for e in &self.exclusions {
                writeln!(w, "  {} ({})", e.path, e.why)?;
            }
        }
        Ok(())
    }
}
