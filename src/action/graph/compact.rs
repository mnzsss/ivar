//! Positional pipe-delimited compact encoding with `#SCHEMA:` headers.

use std::fmt::Write as _;

use crate::action::graph::query::{CalleeInfo, CallerInfo, ImpactResult, SymbolLocation};
use crate::domain::graph::{
    AffectedResult, ComplexityItem, DeadCodeItem, ExploreResult, HierarchyItem, PathResult,
};
use crate::store::graph::db::{edge_kind_to_str, symbol_kind_to_str};

pub const SYMBOL_SCHEMA: &str = "#SCHEMA: id|name|kind|file|line|col|complexity";
pub const HEADING_SCHEMA: &str = "#SCHEMA: level|title|start_line|end_line";
pub const DEAD_CODE_SCHEMA: &str = "#SCHEMA: name|kind|file|line";
pub const COMPLEXITY_SCHEMA: &str = "#SCHEMA: complexity|name|kind|file|line";
pub const HIERARCHY_SCHEMA: &str = "#SCHEMA: symbol|kind|file|bases|implementations";
pub const CALLER_SCHEMA: &str = "#SCHEMA: caller|kind|file|line|edge_kind|confidence";
pub const CALLEE_SCHEMA: &str = "#SCHEMA: callee|kind|file|line|edge_kind|confidence";
pub const IMPACT_SCHEMA: &str = "#SCHEMA: symbol|kind|file|depth|path_via";
pub const AFFECTED_SCHEMA: &str = "#SCHEMA: test_file";
pub const AFFECTED_RECOMMENDATION_SCHEMA: &str = "#SCHEMA: repo|test_file|direct_change|hop_count|edge_kind|provenance|confidence|command|reason|causal_path";
pub const PATH_SCHEMA: &str = "#SCHEMA: step|symbol|kind|file|edge_kind";
pub const RELATION_SCHEMA: &str = "#SCHEMA: source_symbol|source_repo|source_file|direction|target_symbol|target_repo|target_file|edge_kind|provenance|confidence|line|hop_count|cross_repo";
pub const RELATED_MEMORY_SCHEMA: &str = "#SCHEMA: related_memory_path|kind|title|anchors";
pub const EXPLORE_IMPACT_SCHEMA: &str = "#SCHEMA: symbol|repo|file|depth|path_via|cross_repo";
pub const FILE_MATCH_SCHEMA: &str = "#SCHEMA: repo|file|match_kind|line|excerpt|truncated";
/// Explore answers that are not `high` confidence add a trailing `weak` column to
/// file matches and primary symbols, and lead with a confidence record.
pub const FILE_MATCH_WEAK_SCHEMA: &str =
    "#SCHEMA: repo|file|match_kind|line|excerpt|truncated|weak";
pub const SYMBOL_WEAK_SCHEMA: &str = "#SCHEMA: id|name|kind|file|line|col|complexity|weak";
pub const CONFIDENCE_SCHEMA: &str = "#SCHEMA: confidence";

/// Header of the file-match rows of an explore answer.
#[must_use]
pub fn file_match_schema(weak_column: bool) -> &'static str {
    if weak_column {
        FILE_MATCH_WEAK_SCHEMA
    } else {
        FILE_MATCH_SCHEMA
    }
}

/// Header of the primary-symbol rows of an explore answer.
#[must_use]
pub fn explore_symbol_schema(weak_column: bool) -> &'static str {
    if weak_column {
        SYMBOL_WEAK_SCHEMA
    } else {
        SYMBOL_SCHEMA
    }
}
/// Trait for converting domain types and results to compact pipe-delimited string representations.
pub trait ToCompact {
    fn to_compact(&self) -> String;
}

/// Encodes a list of symbol locations:
/// `#SCHEMA: id|name|kind|file|line|col|complexity`
pub fn encode_symbols(symbols: &[SymbolLocation]) -> String {
    let mut out = String::from(SYMBOL_SCHEMA);
    for item in symbols {
        let sym = &item.symbol;
        let id_str = sym.id.map_or_else(String::new, |id| id.to_string());
        let kind = symbol_kind_to_str(&sym.kind);
        let complexity_str = sym.complexity.map_or_else(String::new, |c| c.to_string());
        out.push('\n');
        let _ = write!(
            out,
            "{}|{}|{}|{}|{}|{}|{}",
            id_str,
            sym.name,
            kind,
            item.file_path,
            sym.span.start_line,
            sym.span.start_col,
            complexity_str
        );
    }
    out
}

/// Encodes dead code candidate items:
/// `#SCHEMA: name|kind|file|line`
pub fn encode_dead_code(items: &[DeadCodeItem]) -> String {
    let mut out = String::from(DEAD_CODE_SCHEMA);
    for item in items {
        let kind = symbol_kind_to_str(&item.symbol.kind);
        out.push('\n');
        let _ = write!(
            out,
            "{}|{}|{}|{}",
            item.symbol.name, kind, item.file_path, item.line
        );
    }
    out
}

/// Encodes cyclomatic complexity items:
/// `#SCHEMA: complexity|name|kind|file|line`
pub fn encode_complexity(items: &[ComplexityItem]) -> String {
    let mut out = String::from(COMPLEXITY_SCHEMA);
    for item in items {
        let kind = symbol_kind_to_str(&item.symbol.kind);
        out.push('\n');
        let _ = write!(
            out,
            "{}|{}|{}|{}|{}",
            item.complexity, item.symbol.name, kind, item.file_path, item.line
        );
    }
    out
}

/// Encodes class/struct hierarchy item:
/// `#SCHEMA: symbol|kind|file|bases|implementations`
pub fn encode_hierarchy(item: Option<&HierarchyItem>) -> String {
    let mut out = String::from(HIERARCHY_SCHEMA);
    if let Some(h) = item {
        let kind = symbol_kind_to_str(&h.symbol.kind);
        let bases = h.bases.join(",");
        let impls = h.implementations.join(",");
        out.push('\n');
        let _ = write!(
            out,
            "{}|{}|{}|{}|{}",
            h.symbol.name, kind, h.file_path, bases, impls
        );
    }
    out
}

/// Encodes caller references:
/// `#SCHEMA: caller|kind|file|line|edge_kind|confidence`
pub fn encode_callers(callers: &[CallerInfo]) -> String {
    let mut out = String::from(CALLER_SCHEMA);
    for c in callers {
        let kind = symbol_kind_to_str(&c.caller.kind);
        let edge_kind = edge_kind_to_str(&c.edge_kind);
        out.push('\n');
        let _ = write!(
            out,
            "{}|{}|{}|{}|{}|{:.2}",
            c.caller.name, kind, c.caller_file_path, c.line, edge_kind, c.confidence
        );
    }
    out
}

/// Encodes callee references:
/// `#SCHEMA: callee|kind|file|line|edge_kind|confidence`
pub fn encode_callees(callees: &[CalleeInfo]) -> String {
    let mut out = String::from(CALLEE_SCHEMA);
    for c in callees {
        let kind = c
            .callee_symbol
            .as_ref()
            .map_or_else(|| "".into(), |s| symbol_kind_to_str(&s.kind));
        let file = c.callee_file_path.as_deref().unwrap_or("");
        let edge_kind = edge_kind_to_str(&c.edge_kind);
        out.push('\n');
        let _ = write!(
            out,
            "{}|{}|{}|{}|{}|{:.2}",
            c.callee_name, kind, file, c.line, edge_kind, c.confidence
        );
    }
    out
}

/// Encodes blast-radius impact query result:
/// `#SCHEMA: symbol|kind|file|depth|path_via`
pub fn encode_impact(impact: &ImpactResult) -> String {
    let mut out = String::from(IMPACT_SCHEMA);
    for item in &impact.affected_symbols {
        let kind = symbol_kind_to_str(&item.symbol.kind);
        let path_via = item.path_via.join(",");
        out.push('\n');
        let _ = write!(
            out,
            "{}|{}|{}|{}|{}",
            item.symbol.name, kind, item.file_path, item.depth, path_via
        );
    }
    out
}

/// Encodes affected test files:
/// `#SCHEMA: test_file`
pub fn encode_affected(affected: &AffectedResult) -> String {
    let mut out = String::from(AFFECTED_SCHEMA);
    for test_file in &affected.affected_test_files {
        out.push('\n');
        out.push_str(test_file);
    }
    if !affected.recommendations.is_empty() {
        out.push('\n');
        out.push_str(AFFECTED_RECOMMENDATION_SCHEMA);
        for rec in &affected.recommendations {
            let cmd_str = rec.command.as_deref().unwrap_or("");
            let causal_str: Vec<String> = rec
                .causal_path
                .iter()
                .map(|step| {
                    format!(
                        "{} -[{}]-> {}",
                        step.source,
                        step.edge_kind.as_str(),
                        step.target
                    )
                })
                .collect();
            let causal_path_formatted = causal_str.join(" ; ");
            out.push('\n');
            let _ = write!(
                out,
                "{}|{}|{}|{}|{}|{}|{:.2}|{}|{}|{}",
                rec.repo,
                rec.test_file,
                rec.direct_change,
                rec.hop_count,
                rec.edge_kind.as_str(),
                rec.provenance.as_str(),
                rec.confidence,
                cmd_str,
                rec.reason,
                causal_path_formatted
            );
        }
    }
    out
}

/// Encodes path between symbols:
/// `#SCHEMA: step|symbol|kind|file|edge_kind`
pub fn encode_path(path: Option<&PathResult>) -> String {
    let mut out = String::from(PATH_SCHEMA);
    if let Some(p) = path {
        for (idx, step) in p.steps.iter().enumerate() {
            let edge_kind = edge_kind_to_str(&step.edge_kind);
            out.push('\n');
            let _ = write!(out, "{}|{}|||{}", idx + 1, step.target, edge_kind);
        }
    }
    out
}

pub(crate) enum ExploreRecord<'a> {
    FileMatch(&'a crate::domain::graph::FileMatch),
    PrimarySymbol(&'a crate::domain::graph::SymbolSnippet),
    DirectRelation(&'a crate::domain::graph::OperationalRelation),
    TransitiveConsumer(&'a crate::domain::graph::ExploreImpact),
}
impl ExploreRecord<'_> {
    pub(crate) fn write_to(&self, out: &mut impl std::fmt::Write) -> std::fmt::Result {
        self.write_row(out, false)
    }

    /// Writes the row, with the trailing `weak` column when `weak_column` is set.
    pub(crate) fn write_row(
        &self,
        out: &mut impl std::fmt::Write,
        weak_column: bool,
    ) -> std::fmt::Result {
        match self {
            Self::FileMatch(fm) => {
                let kind_str = match fm.match_kind {
                    crate::domain::graph::FileMatchKind::ExactPath => "exact_path",
                    crate::domain::graph::FileMatchKind::ExactBasename => "exact_basename",
                    crate::domain::graph::FileMatchKind::PinnedPath => "pinned_path",
                    crate::domain::graph::FileMatchKind::Content => "content",
                };
                write!(
                    out,
                    "{}|{}|{}|{}|",
                    fm.repo, fm.file_path, kind_str, fm.start_line
                )?;
                for ch in fm.excerpt.chars() {
                    out.write_char(match ch {
                        '\n' => ' ',
                        '|' => '/',
                        other => other,
                    })?;
                }
                write!(out, "|{}", fm.content_truncated)?;
                if weak_column {
                    write!(out, "|{}", fm.weak)?;
                }
                Ok(())
            }
            Self::PrimarySymbol(snippet) => {
                let sym = &snippet.symbol;
                if let Some(id) = sym.id {
                    write!(out, "{id}")?;
                }
                write!(
                    out,
                    "|{}|{}|{}|{}|{}|",
                    sym.name,
                    symbol_kind_to_str(&sym.kind),
                    snippet.file_path,
                    sym.span.start_line,
                    sym.span.start_col
                )?;
                if let Some(value) = sym.complexity {
                    write!(out, "{value}")?;
                }
                if weak_column {
                    write!(out, "|{}", snippet.weak)?;
                }
                Ok(())
            }
            Self::DirectRelation(rel) => {
                write!(
                    out,
                    "{}|{}|{}|{}|{}|{}|{}|{}|{}|{:.2}|{}|{}|{}",
                    rel.source.symbol_name,
                    rel.source.repo,
                    rel.source.file_path,
                    match rel.direction {
                        crate::domain::graph::RelationDirection::Incoming => "incoming",
                        crate::domain::graph::RelationDirection::Outgoing => "outgoing",
                    },
                    rel.target.symbol_name,
                    rel.target.repo,
                    rel.target.file_path,
                    rel.edge_kind.as_str(),
                    rel.provenance.as_str(),
                    rel.confidence,
                    rel.line,
                    rel.hop_count,
                    rel.cross_repo
                )
            }
            Self::TransitiveConsumer(consumer) => {
                write!(
                    out,
                    "{}|{}|{}|{}|",
                    consumer.symbol_name, consumer.repo, consumer.file_path, consumer.depth
                )?;
                for (index, name) in consumer.path_via.iter().enumerate() {
                    if index != 0 {
                        out.write_str(" -> ")?;
                    }
                    out.write_str(name)?;
                }
                write!(out, "|{}", consumer.cross_repo)
            }
        }
    }
}

pub(crate) fn write_explore(
    explore: &ExploreResult,
    out: &mut impl std::fmt::Write,
) -> std::fmt::Result {
    let mut has_emitted = false;
    let weak_column = !explore.confidence.is_high();
    if weak_column {
        write!(out, "{CONFIDENCE_SCHEMA}\n{}", explore.confidence.as_str())?;
        has_emitted = true;
    }
    if !explore.file_matches.is_empty() {
        if has_emitted {
            out.write_char('\n')?;
        }
        out.write_str(file_match_schema(weak_column))?;
        has_emitted = true;
        for fm in &explore.file_matches {
            out.write_char('\n')?;
            ExploreRecord::FileMatch(fm).write_row(out, weak_column)?;
        }
    }
    if !explore.primary_symbols.is_empty() || explore.file_matches.is_empty() {
        if has_emitted {
            out.write_char('\n')?;
        }
        out.write_str(explore_symbol_schema(weak_column))?;
        has_emitted = true;
        for sym_snippet in &explore.primary_symbols {
            out.write_char('\n')?;
            ExploreRecord::PrimarySymbol(sym_snippet).write_row(out, weak_column)?;
        }
    }
    if !explore.direct_relations.is_empty() {
        if has_emitted {
            out.write_char('\n')?;
        }
        out.write_str(RELATION_SCHEMA)?;
        has_emitted = true;
        for rel in &explore.direct_relations {
            out.write_char('\n')?;
            ExploreRecord::DirectRelation(rel).write_to(out)?;
        }
    }
    if !explore.transitive_consumers.is_empty() {
        if has_emitted {
            out.write_char('\n')?;
        }
        out.write_str(EXPLORE_IMPACT_SCHEMA)?;
        has_emitted = true;
        for c in &explore.transitive_consumers {
            out.write_char('\n')?;
            ExploreRecord::TransitiveConsumer(c).write_to(out)?;
        }
    }
    if !explore.related_memory.is_empty() {
        if has_emitted {
            out.write_char('\n')?;
        }
        out.write_str(RELATED_MEMORY_SCHEMA)?;
        for page in &explore.related_memory {
            write!(out, "\n{}|{}|", page.path, page.kind)?;
            for ch in page.title.chars() {
                out.write_char(match ch {
                    '\n' => ' ',
                    '|' => '/',
                    other => other,
                })?;
            }
            write!(out, "|{}", page.anchors)?;
        }
    }
    Ok(())
}

struct ExploreDisplay<'a>(&'a ExploreResult);

impl std::fmt::Display for ExploreDisplay<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write_explore(self.0, f)
    }
}

/// Encodes explore results combining primary symbols, entry points, direct relations, and transitive consumers.
pub fn encode_explore(explore: &ExploreResult) -> String {
    ExploreDisplay(explore).to_string()
}

impl ToCompact for &[SymbolLocation] {
    fn to_compact(&self) -> String {
        encode_symbols(self)
    }
}

impl ToCompact for Vec<SymbolLocation> {
    fn to_compact(&self) -> String {
        encode_symbols(self)
    }
}

impl ToCompact for &[DeadCodeItem] {
    fn to_compact(&self) -> String {
        encode_dead_code(self)
    }
}

impl ToCompact for Vec<DeadCodeItem> {
    fn to_compact(&self) -> String {
        encode_dead_code(self)
    }
}

impl ToCompact for &[ComplexityItem] {
    fn to_compact(&self) -> String {
        encode_complexity(self)
    }
}

impl ToCompact for Vec<ComplexityItem> {
    fn to_compact(&self) -> String {
        encode_complexity(self)
    }
}

impl ToCompact for Option<&HierarchyItem> {
    fn to_compact(&self) -> String {
        encode_hierarchy(*self)
    }
}

impl ToCompact for Option<HierarchyItem> {
    fn to_compact(&self) -> String {
        encode_hierarchy(self.as_ref())
    }
}

impl ToCompact for HierarchyItem {
    fn to_compact(&self) -> String {
        encode_hierarchy(Some(self))
    }
}

impl ToCompact for &[CallerInfo] {
    fn to_compact(&self) -> String {
        encode_callers(self)
    }
}

impl ToCompact for Vec<CallerInfo> {
    fn to_compact(&self) -> String {
        encode_callers(self)
    }
}

impl ToCompact for &[CalleeInfo] {
    fn to_compact(&self) -> String {
        encode_callees(self)
    }
}

impl ToCompact for Vec<CalleeInfo> {
    fn to_compact(&self) -> String {
        encode_callees(self)
    }
}

impl ToCompact for ImpactResult {
    fn to_compact(&self) -> String {
        encode_impact(self)
    }
}

impl ToCompact for &ImpactResult {
    fn to_compact(&self) -> String {
        encode_impact(self)
    }
}

impl ToCompact for AffectedResult {
    fn to_compact(&self) -> String {
        encode_affected(self)
    }
}

impl ToCompact for &AffectedResult {
    fn to_compact(&self) -> String {
        encode_affected(self)
    }
}

impl ToCompact for PathResult {
    fn to_compact(&self) -> String {
        encode_path(Some(self))
    }
}

impl ToCompact for &PathResult {
    fn to_compact(&self) -> String {
        encode_path(Some(self))
    }
}

impl ToCompact for Option<PathResult> {
    fn to_compact(&self) -> String {
        encode_path(self.as_ref())
    }
}

impl ToCompact for &Option<PathResult> {
    fn to_compact(&self) -> String {
        encode_path(self.as_ref())
    }
}

impl ToCompact for ExploreResult {
    fn to_compact(&self) -> String {
        encode_explore(self)
    }
}

impl ToCompact for &ExploreResult {
    fn to_compact(&self) -> String {
        encode_explore(self)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/graph/compact.rs"]
mod tests;
