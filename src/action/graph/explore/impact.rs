use std::collections::{HashMap, HashSet};

use crate::action::graph::query::{self, QueryError, SymbolLocation};
use crate::domain::graph::{
    CallFlowItem, EdgeKind, ExploreImpact, OperationalRelation, Provenance, RelationDirection,
    RelationEndpoint,
};
use crate::store::graph::db::GraphDb;

use super::error::ExploreError;

type SeenRelations = HashSet<(
    String,
    String,
    String,
    String,
    String,
    String,
    usize,
    EdgeKind,
)>;

const TYPE_KINDS: &str = ",struct,enum,class,trait,interface,impl,";
const CALLABLE_KINDS: &str = ",fn,method,";
const MODULE_KINDS: &str = ",mod,";
const ANY_KIND: &str = "";

/// Tells whether a call the index left unlinked may still be to a hall symbol,
/// judged by name alone. Answers are kept because call names repeat.
struct HallNames<'a> {
    db: &'a GraphDb,
    asked: HashMap<String, bool>,
}

impl HallNames<'_> {
    /// Only the last two parts of the name count: a bare `foo` needs a symbol
    /// of that name; `q::foo` or `q.foo` needs `q` to be a hall type, or `foo`
    /// a hall function or method with `q` being `Self`, a hall module, an
    /// exported hall constant, or the name of a TypeScript or JavaScript file.
    fn may_declare(&mut self, callee: &str) -> Result<bool, ExploreError> {
        if let Some(&answer) = self.asked.get(callee) {
            return Ok(answer);
        }
        let path = callee.replace("::", ".");
        let mut parts = path.rsplit('.');
        let name = parts.next().unwrap_or_default();
        let answer = match parts.next() {
            None => self.declares(name, ANY_KIND)?,
            Some(qualifier) => {
                self.declares(qualifier, TYPE_KINDS)?
                    || (self.declares(name, CALLABLE_KINDS)?
                        && (qualifier == "Self"
                            || self.declares(qualifier, MODULE_KINDS)?
                            || self.exports_const(qualifier)?
                            || self.names_script_file(qualifier)?))
            }
        };
        self.asked.insert(callee.to_owned(), answer);
        Ok(answer)
    }

    /// Whether a visible symbol has this name and one of the comma-wrapped
    /// `kinds`, or any kind when `kinds` is empty.
    fn declares(&self, name: &str, kinds: &str) -> Result<bool, ExploreError> {
        self.any(
            "SELECT EXISTS (SELECT 1 FROM visible_symbols \
             WHERE name = ?1 AND (?2 = '' OR instr(?2, ',' || kind || ',')))",
            [name, kinds],
        )
    }

    /// Whether a visible constant of this name is exported where it is
    /// declared. A local one is only a value: with a `const out` anywhere in
    /// the hall, `out.push` would be listed.
    fn exports_const(&self, name: &str) -> Result<bool, ExploreError> {
        self.any(
            "SELECT EXISTS (SELECT 1 FROM visible_symbols \
             WHERE name = ?1 AND kind = 'const' AND is_exported)",
            [name],
        )
    }

    /// Whether a visible TypeScript or JavaScript file is named `stem`, as
    /// `import * as stem` of it would be. Those files declare no module symbol.
    fn names_script_file(&self, stem: &str) -> Result<bool, ExploreError> {
        self.any(
            "WITH script(ext) AS \
             (VALUES ('.ts'), ('.tsx'), ('.js'), ('.jsx'), ('.mjs'), ('.cjs')) \
             SELECT EXISTS (SELECT 1 FROM visible_files, script \
             WHERE substr('/' || path, -length('/' || ?1 || ext)) = '/' || ?1 || ext)",
            [stem],
        )
    }

    /// The answer of a `SELECT EXISTS` query.
    fn any(&self, sql: &str, params: impl rusqlite::Params) -> Result<bool, ExploreError> {
        let found = self
            .db
            .conn()
            .prepare_cached(sql)
            .and_then(|mut stmt| stmt.query_row(params, |row| row.get(0)))
            .map_err(QueryError::from)?;
        Ok(found)
    }
}

pub(crate) struct RelationsAnalysis {
    pub(crate) call_flows: Vec<CallFlowItem>,
    pub(crate) direct_relations: Vec<OperationalRelation>,
    pub(crate) entry_points: Vec<OperationalRelation>,
}

pub(crate) fn collect_relations(
    db: &GraphDb,
    candidates: &[SymbolLocation],
    repo: Option<&str>,
) -> Result<RelationsAnalysis, ExploreError> {
    let mut call_flows = Vec::new();
    let mut seen_flows = HashSet::new();
    let mut direct_relations = Vec::new();
    let mut entry_points = Vec::new();
    let mut seen_relations = HashSet::new();
    let mut hall_names = HallNames {
        db,
        asked: HashMap::new(),
    };

    for candidate in candidates {
        let candidate_endpoint = RelationEndpoint {
            repo: candidate.symbol.repo.clone(),
            file_path: candidate.file_path.clone(),
            symbol_name: candidate.symbol.name.clone(),
            symbol_kind: Some(candidate.symbol.kind.clone()),
        };

        collect_caller_relations(
            db,
            candidate,
            repo,
            &candidate_endpoint,
            &mut seen_flows,
            &mut seen_relations,
            &mut call_flows,
            &mut direct_relations,
            &mut entry_points,
        )?;

        if let Some(sym_id) = candidate.symbol.id {
            collect_callee_relations(
                db,
                candidate,
                &candidate_endpoint,
                sym_id,
                &mut hall_names,
                &mut seen_flows,
                &mut seen_relations,
                &mut call_flows,
                &mut direct_relations,
            )?;
        }
    }

    sort_relations_analysis(&mut call_flows, &mut direct_relations, &mut entry_points);

    Ok(RelationsAnalysis {
        call_flows,
        direct_relations,
        entry_points,
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "carries the shared per-candidate accumulators"
)]
fn collect_caller_relations(
    db: &GraphDb,
    candidate: &SymbolLocation,
    repo: Option<&str>,
    candidate_endpoint: &RelationEndpoint,
    seen_flows: &mut HashSet<(String, String, usize)>,
    seen_relations: &mut SeenRelations,
    call_flows: &mut Vec<CallFlowItem>,
    direct_relations: &mut Vec<OperationalRelation>,
    entry_points: &mut Vec<OperationalRelation>,
) -> Result<(), ExploreError> {
    let callers = match candidate.symbol.id {
        Some(id) => query::get_callers_of(db, id, 0.7)?,
        None => query::get_callers(db, &candidate.symbol.name, repo, true, 0.7)?,
    };
    for caller in callers {
        let flow_key = (
            caller.caller.name.clone(),
            candidate.symbol.name.clone(),
            caller.line,
        );
        if seen_flows.insert(flow_key) {
            call_flows.push(CallFlowItem {
                caller: caller.caller.name.clone(),
                callee: candidate.symbol.name.clone(),
                edge_kind: caller.edge_kind.clone(),
                provenance: caller.provenance,
                line: caller.line,
            });
        }

        let caller_endpoint = RelationEndpoint {
            repo: caller.caller.repo.clone(),
            file_path: caller.caller_file_path.clone(),
            symbol_name: caller.caller.name.clone(),
            symbol_kind: Some(caller.caller.kind.clone()),
        };
        let is_cross_repo = caller.caller.repo != candidate.symbol.repo;
        let rel_key = (
            caller_endpoint.repo.clone(),
            caller_endpoint.file_path.clone(),
            caller_endpoint.symbol_name.clone(),
            candidate_endpoint.repo.clone(),
            candidate_endpoint.file_path.clone(),
            candidate_endpoint.symbol_name.clone(),
            caller.line,
            caller.edge_kind.clone(),
        );
        if seen_relations.insert(rel_key) {
            let rel = OperationalRelation {
                source: caller_endpoint,
                target: candidate_endpoint.clone(),
                direction: RelationDirection::Incoming,
                edge_kind: caller.edge_kind,
                provenance: caller.provenance,
                confidence: caller.confidence,
                line: caller.line,
                hop_count: 1,
                cross_repo: is_cross_repo,
            };
            // Check if this incoming caller serves as an entry point (e.g. exported or CLI/root caller)
            if caller.caller.is_exported
                || caller.caller_file_path.contains("cli")
                || caller.caller_file_path.contains("main")
            {
                entry_points.push(rel.clone());
            }
            direct_relations.push(rel);
        }
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "carries the shared per-candidate accumulators"
)]
fn collect_callee_relations(
    db: &GraphDb,
    candidate: &SymbolLocation,
    candidate_endpoint: &RelationEndpoint,
    sym_id: i64,
    hall_names: &mut HallNames<'_>,
    seen_flows: &mut HashSet<(String, String, usize)>,
    seen_relations: &mut SeenRelations,
    call_flows: &mut Vec<CallFlowItem>,
    direct_relations: &mut Vec<OperationalRelation>,
) -> Result<(), ExploreError> {
    for site in query::get_references_of(db, sym_id)? {
        let rel_key = (
            site.repo.clone(),
            site.file_path.clone(),
            String::new(),
            candidate_endpoint.repo.clone(),
            candidate_endpoint.file_path.clone(),
            candidate_endpoint.symbol_name.clone(),
            site.line,
            EdgeKind::References,
        );
        if seen_relations.insert(rel_key) {
            direct_relations.push(OperationalRelation {
                cross_repo: site.repo != candidate.symbol.repo,
                source: RelationEndpoint {
                    repo: site.repo,
                    file_path: site.file_path,
                    symbol_name: String::new(),
                    symbol_kind: None,
                },
                target: candidate_endpoint.clone(),
                direction: RelationDirection::Incoming,
                edge_kind: EdgeKind::References,
                provenance: Provenance::Extracted,
                confidence: 1.0,
                line: site.line,
                hop_count: 1,
            });
        }
    }

    let callees = query::get_callees(db, sym_id)?;
    for callee in callees {
        // Only calls: an unlinked HTTP edge names a route, not a symbol.
        if callee.edge_kind == EdgeKind::Calls
            && callee.callee_symbol.is_none()
            && !hall_names.may_declare(&callee.callee_name)?
        {
            continue;
        }
        let flow_key = (
            candidate.symbol.name.clone(),
            callee.callee_name.clone(),
            callee.line,
        );
        if seen_flows.insert(flow_key) {
            call_flows.push(CallFlowItem {
                caller: candidate.symbol.name.clone(),
                callee: callee.callee_name.clone(),
                edge_kind: callee.edge_kind.clone(),
                provenance: callee.provenance,
                line: callee.line,
            });
        }

        let callee_repo = callee
            .callee_symbol
            .as_ref()
            .map(|s| s.repo.clone())
            .unwrap_or_else(|| candidate.symbol.repo.clone());
        let callee_file_path = callee.callee_file_path.clone().unwrap_or_default();
        let callee_kind = callee.callee_symbol.as_ref().map(|s| s.kind.clone());

        let target_endpoint = RelationEndpoint {
            repo: callee_repo.clone(),
            file_path: callee_file_path,
            symbol_name: callee.callee_name.clone(),
            symbol_kind: callee_kind,
        };
        let is_cross_repo = callee_repo != candidate.symbol.repo;
        let rel_key = (
            candidate_endpoint.repo.clone(),
            candidate_endpoint.file_path.clone(),
            candidate_endpoint.symbol_name.clone(),
            target_endpoint.repo.clone(),
            target_endpoint.file_path.clone(),
            target_endpoint.symbol_name.clone(),
            callee.line,
            callee.edge_kind.clone(),
        );
        if seen_relations.insert(rel_key) {
            direct_relations.push(OperationalRelation {
                source: candidate_endpoint.clone(),
                target: target_endpoint,
                direction: RelationDirection::Outgoing,
                edge_kind: callee.edge_kind,
                provenance: callee.provenance,
                confidence: callee.confidence,
                line: callee.line,
                hop_count: 1,
                cross_repo: is_cross_repo,
            });
        }
    }
    Ok(())
}

/// Deterministic sorting for direct relations, entry points, and call flows.
fn sort_relations_analysis(
    call_flows: &mut [CallFlowItem],
    direct_relations: &mut [OperationalRelation],
    entry_points: &mut [OperationalRelation],
) {
    direct_relations.sort_by(|a, b| {
        a.cross_repo
            .cmp(&b.cross_repo)
            .then_with(|| a.source.repo.cmp(&b.source.repo))
            .then_with(|| a.source.file_path.cmp(&b.source.file_path))
            .then_with(|| a.source.symbol_name.cmp(&b.source.symbol_name))
            .then_with(|| a.target.symbol_name.cmp(&b.target.symbol_name))
            .then_with(|| a.line.cmp(&b.line))
    });

    entry_points.sort_by(|a, b| {
        a.source
            .repo
            .cmp(&b.source.repo)
            .then_with(|| a.source.file_path.cmp(&b.source.file_path))
            .then_with(|| a.source.symbol_name.cmp(&b.source.symbol_name))
            .then_with(|| a.line.cmp(&b.line))
    });

    call_flows.sort_by(|a, b| {
        a.caller
            .cmp(&b.caller)
            .then_with(|| a.callee.cmp(&b.callee))
            .then_with(|| a.line.cmp(&b.line))
    });
}

pub(crate) fn collect_impact(
    db: &GraphDb,
    candidates: &[SymbolLocation],
) -> Result<(Option<String>, Vec<ExploreImpact>), ExploreError> {
    let mut transitive_consumers = Vec::new();
    let impact_summary = if let Some(primary) = candidates.first() {
        if let Some(sym_id) = primary.symbol.id {
            let impact = query::get_impact(db, sym_id, 3)?;
            let total_callers = impact.total_affected;
            let total_files = impact.affected_files.len();

            for item in impact.affected_symbols {
                let is_cross_repo = item.symbol.repo != primary.symbol.repo;
                transitive_consumers.push(ExploreImpact {
                    symbol_name: item.symbol.name,
                    repo: item.symbol.repo,
                    file_path: item.file_path,
                    depth: item.depth,
                    path_via: item.path_via,
                    cross_repo: is_cross_repo,
                });
            }
            transitive_consumers.sort_by(|a, b| {
                a.depth
                    .cmp(&b.depth)
                    .then_with(|| a.repo.cmp(&b.repo))
                    .then_with(|| a.file_path.cmp(&b.file_path))
                    .then_with(|| a.symbol_name.cmp(&b.symbol_name))
            });

            if total_callers == 0 {
                Some(format!(
                    "Modifying '{}' has no known downstream callers.",
                    primary.symbol.name
                ))
            } else {
                let caller_str = if total_callers == 1 {
                    "1 caller"
                } else {
                    &format!("{total_callers} callers")
                };
                let file_str = if total_files == 1 {
                    "1 file"
                } else {
                    &format!("{total_files} files")
                };
                Some(format!(
                    "Modifying '{}' directly impacts {} across {}.",
                    primary.symbol.name, caller_str, file_str
                ))
            }
        } else {
            None
        }
    } else {
        None
    };

    Ok((impact_summary, transitive_consumers))
}
