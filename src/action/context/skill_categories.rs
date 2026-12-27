//! Local, read-only ranking of skill suggestions.

use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use crate::action::global::Global;
use crate::action::{Ctx, read_manifest};
use crate::domain::context::{ContextSource, Part, Scope, SourceClass};
use crate::domain::provider::Provider;
use crate::domain::session::SessionState;
use crate::error::{Failure, Outcome, Report};
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::memory::db::{ReadOnlyOpen, open_current_read_only};
use crate::store::memory::observations;
use crate::store::memory::retention::{SESSION_RETENTION_DAYS, cutoff_before};

use super::inspect::{SkillLocation, repo_worktrees};
use super::scan::{self, Scan};
use super::selection::Metadata;
use super::tool_usage::UsageIndex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum SkillPhase {
    Exploration,
    Plan,
    Execution,
}

#[derive(Debug)]
pub struct SkillCategoryInput {
    pub query: String,
    pub repo: Option<String>,
    pub phase: Option<SkillPhase>,
}

#[derive(Clone)]
struct RankEntry {
    id: String,
    scope: String,
    name: String,
    description: String,
    observed_repo: Option<String>,
}

#[derive(Debug, Serialize)]
struct RankedSkill {
    id: String,
    scope: String,
    name: String,
    description: String,
    category: Vec<String>,
    score: u32,
    reasons: Vec<String>,
    exposure: &'static str,
}

fn tokens(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn category_boost(query: &BTreeSet<String>, path: &[String]) -> u32 {
    if path.iter().any(|term| query.contains(term)) {
        2
    } else {
        0
    }
}

fn phase_boost(phase: Option<SkillPhase>, metadata: &str) -> u32 {
    let terms = match phase {
        Some(SkillPhase::Exploration) => "explore research discover explorar investigar pesquisar",
        Some(SkillPhase::Plan) => "plan design requirements planejar plano requisitos",
        Some(SkillPhase::Execution) => "execute implement test executar implementar testar",
        None => return 0,
    };
    let metadata = tokens(metadata);
    u32::from(terms.split_whitespace().any(|term| metadata.contains(term)))
}

fn meaningful(term: &str) -> bool {
    term.chars().count() > 1
        && !matches!(
            term,
            "a" | "an"
                | "and"
                | "are"
                | "as"
                | "at"
                | "be"
                | "by"
                | "for"
                | "from"
                | "in"
                | "is"
                | "it"
                | "of"
                | "on"
                | "or"
                | "that"
                | "the"
                | "this"
                | "to"
                | "with"
                | "you"
                | "ao"
                | "aos"
                | "com"
                | "da"
                | "das"
                | "de"
                | "do"
                | "dos"
                | "em"
                | "na"
                | "nas"
                | "no"
                | "nos"
                | "os"
                | "ou"
                | "para"
                | "por"
                | "que"
                | "se"
                | "um"
                | "uma"
        )
        && term.chars().any(char::is_alphabetic)
}

fn rank(
    query: &str,
    entries: Vec<RankEntry>,
    repo: Option<&str>,
    phase: Option<SkillPhase>,
) -> Vec<RankedSkill> {
    rank_with_mode(query, entries, repo, phase, false)
}

fn rank_with_mode(
    query: &str,
    entries: Vec<RankEntry>,
    repo: Option<&str>,
    phase: Option<SkillPhase>,
    flat: bool,
) -> Vec<RankedSkill> {
    let query = tokens(query);
    let metadata: Vec<_> = entries
        .iter()
        .map(|e| format!("{} {}", e.name, e.description))
        .collect();
    let mut support = BTreeMap::new();
    for text in &metadata {
        for token in tokens(text).into_iter().filter(|t| meaningful(t)) {
            *support.entry(token).or_insert(0) += 1;
        }
    }
    let mut ranked = Vec::new();
    for (entry, metadata) in entries.into_iter().zip(metadata) {
        let mut row = RankedSkill {
            id: entry.id,
            scope: entry.scope,
            name: entry.name,
            description: entry.description,
            category: Vec::new(),
            score: 0,
            reasons: Vec::new(),
            exposure: "unknown",
        };
        for (field, points, text) in [("name", 4, &row.name), ("description", 2, &row.description)]
        {
            for term in query.intersection(&tokens(text)) {
                row.score += points;
                row.reasons.push(format!("{field}:{term}"));
            }
        }
        if !flat {
            let mut shared: Vec<_> = tokens(&metadata)
                .into_iter()
                .filter_map(|term| Some((*support.get(&term).filter(|&&n| n > 1)?, term)))
                .collect();
            shared.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            row.category = shared.into_iter().take(2).map(|(_, term)| term).collect();
            let category = category_boost(&query, &row.category);
            let alignment = phase_boost(phase, &metadata);
            for (points, reason) in [
                (category, "category:match"),
                (alignment, "phase:metadata"),
                (
                    u32::from(repo.is_some_and(|r| row.scope.strip_prefix("repo:") == Some(r))),
                    "scope:repo",
                ),
                (
                    u32::from(repo.is_some() && entry.observed_repo.as_deref() == repo),
                    "observed:repo",
                ),
            ] {
                if points > 0 {
                    row.score += points;
                    row.reasons.push(reason.into());
                }
            }
        }
        ranked.push(row);
    }
    ranked.sort_by(|a, b| b.score.cmp(&a.score).then(a.id.cmp(&b.id)));
    ranked.truncate(8);
    ranked
}

#[cfg(test)]
#[path = "../../../tests/unit/action/context/skill_categories.rs"]
mod tests;

#[derive(Debug, Serialize)]
pub struct SkillCategoryReport {
    schema: &'static str,
    repo: Option<String>,
    phase: Option<SkillPhase>,
    history: &'static str,
    candidates: Vec<RankedSkill>,
    #[serde(skip_serializing_if = "Option::is_none")]
    flat_candidates: Option<Vec<RankedSkill>>,
}

impl crate::error::WriteHuman for SkillCategoryReport {
    fn write_human(&self, w: &mut impl std::io::Write) -> std::io::Result<()> {
        writeln!(
            w,
            "Skill suggestions (repo: {}, phase: {}, history: {})",
            self.repo.as_deref().unwrap_or("none"),
            self.phase
                .and_then(|p| clap::ValueEnum::to_possible_value(&p))
                .map_or("none".to_owned(), |p| p.get_name().to_owned()),
            self.history
        )?;
        write_candidates(w, &self.candidates)?;
        if let Some(flat) = &self.flat_candidates {
            writeln!(w, "Metadata-only control")?;
            write_candidates(w, flat)?;
        }
        Ok(())
    }
}

fn write_candidates(
    w: &mut impl std::io::Write,
    candidates: &[RankedSkill],
) -> std::io::Result<()> {
    for row in candidates {
        writeln!(
            w,
            "  {} [{}] {} — {} (score {}, exposure {}, category {})",
            row.id,
            row.scope,
            row.name,
            row.description,
            row.score,
            row.exposure,
            row.category.join("/")
        )?;
        if !row.reasons.is_empty() {
            writeln!(w, "    {}", row.reasons.join(", "))?;
        }
    }
    Ok(())
}

/// Rank the local catalog and any directly attributable retained use.
///
/// # Errors
///
/// Returns a failure when the query is empty, the explicit repo is invalid,
/// or the Hall and its repository view cannot be resolved.
pub fn suggest(ctx: &Ctx, input: SkillCategoryInput) -> Outcome<SkillCategoryReport> {
    suggest_with_control(ctx, input, false)
}

/// Compare ranked suggestions with a metadata-only control on the same local inventory.
///
/// # Errors
///
/// Returns the same input and inventory failures as [`suggest`].
pub fn evaluate(ctx: &Ctx, input: SkillCategoryInput) -> Outcome<SkillCategoryReport> {
    suggest_with_control(ctx, input, true)
}

fn suggest_with_control(
    ctx: &Ctx,
    input: SkillCategoryInput,
    compare_flat: bool,
) -> Outcome<SkillCategoryReport> {
    let SkillCategoryInput { query, repo, phase } = input;
    if query.trim().is_empty() {
        return Err(Failure::blocked(
            "context.empty_query",
            "The skill query must be non-empty.",
        ));
    }
    let layout = Layout::discover(&ctx.cwd)?;
    let hall = layout.as_ref().map(read_manifest).transpose()?;
    let repos = layout
        .as_ref()
        .map(|layout| repo_worktrees(layout, &ctx.cwd))
        .transpose()?
        .unwrap_or_default();
    let repo = resolve_repo(repo, hall.as_ref(), &repos, &ctx.cwd)?;
    let global = ctx.home().and_then(|_| Global::read(ctx).ok());
    let scan = scan::walk_for_skill_ranking(layout.as_ref(), &repos, ctx.home());
    let inventory = inventory(&scan);
    let mut sources: Vec<_> = inventory.iter().map(|skill| skill.source).collect();
    sources.sort_by_key(|source| &source.id);
    let locations = inventory
        .iter()
        .map(|skill| (skill.source.id.clone(), skill.location()))
        .collect();
    let mut index = UsageIndex::direct(&sources, &locations);
    let hall_state = layout
        .as_ref()
        .zip(hall.as_ref())
        .map(|(layout, manifest)| HallState::new(layout, manifest, &ctx.cwd));
    let mut entries = BTreeMap::new();
    let mut available = BTreeSet::new();
    for skill in &inventory {
        let real = fs::canonicalize(skill.path).ok();
        let projected = hall_state
            .as_ref()
            .and_then(|hall| hall.projections.get(real.as_deref()?));
        let exposure = exposure(skill, hall_state.as_ref(), global.as_ref(), real.as_deref());
        if exposure == Exposure::Excluded {
            continue;
        }
        let id = index.skill_unit(&skill.source.id).to_string();
        if exposure == Exposure::Available || projected.is_some() {
            available.insert(id.clone());
        }
        if let Some(projected) = projected {
            for (name, path) in projected {
                index.add_skill_alias(name, path, &skill.source.id);
            }
        }
        let entry = RankEntry {
            id: id.clone(),
            scope: skill.source.scope.to_string(),
            name: skill.name.clone(),
            description: skill.description.clone(),
            observed_repo: None,
        };
        if id == skill.source.id.as_str() {
            entries.insert(id, entry);
        } else {
            entries.entry(id).or_insert(entry);
        }
    }
    let evidence = layout
        .as_ref()
        .and_then(|layout| observed_repos(layout, &index))
        .unwrap_or_default();
    Ok(Report::new(ranked_report(
        &query,
        repo,
        phase,
        entries,
        &available,
        evidence,
        compare_flat,
    )))
}

fn ranked_report(
    query: &str,
    repo: Option<String>,
    phase: Option<SkillPhase>,
    mut entries: BTreeMap<String, RankEntry>,
    available: &BTreeSet<String>,
    mut evidence: BTreeMap<String, BTreeSet<String>>,
    compare_flat: bool,
) -> SkillCategoryReport {
    evidence.retain(|id, _| entries.contains_key(id));
    for (id, labels) in &evidence {
        if let Some(entry) = entries.get_mut(id) {
            entry.observed_repo = unique_repo(labels).cloned();
        }
    }
    let history = if evidence.is_empty() {
        "unknown"
    } else {
        "observed"
    };
    let entries: Vec<_> = entries.into_values().collect();
    let mut flat_candidates =
        compare_flat.then(|| rank_with_mode(query, entries.clone(), repo.as_deref(), phase, true));
    let mut candidates = rank(query, entries, repo.as_deref(), phase);
    for row in candidates
        .iter_mut()
        .chain(flat_candidates.iter_mut().flatten())
    {
        if available.contains(&row.id) {
            row.exposure = "available";
        }
    }
    for row in &mut candidates {
        if let Some(labels) = evidence.get(&row.id) {
            row.reasons.push("observed:direct".into());
            if labels.len() > 1 {
                row.reasons.push("history:repo_disputed".into());
            }
        }
    }
    SkillCategoryReport {
        schema: "ivar.context.skills/1",
        repo,
        phase,
        history,
        candidates,
        flat_candidates,
    }
}

fn resolve_repo(
    explicit: Option<String>,
    manifest: Option<&Manifest>,
    repos: &[(String, Utf8PathBuf)],
    cwd: &Utf8Path,
) -> Result<Option<String>, Failure> {
    if let Some(repo) = explicit {
        if manifest.is_some_and(|m| m.repos().iter().any(|r| r.name().as_str() == repo)) {
            return Ok(Some(repo));
        }
        return Err(Failure::blocked(
            "context.unknown_repo",
            "The repo must be registered in the current Hall.",
        ));
    }
    let cwd = fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_owned());
    let mut matches = repos
        .iter()
        .filter(|(_, root)| fs::canonicalize(root).is_ok_and(|root| cwd.starts_with(root)));
    let first = matches.next();
    Ok(first
        .filter(|_| matches.next().is_none())
        .map(|(name, _)| name.clone()))
}

struct Skill<'a> {
    source: &'a ContextSource,
    path: &'a Utf8Path,
    folder: &'a str,
    name: String,
    description: String,
    qualified_name: Option<String>,
}

impl Skill<'_> {
    fn location(&self) -> SkillLocation {
        SkillLocation {
            path: self.path.to_owned(),
            name: Some(self.name.clone()),
            description: Some(self.description.clone()),
            qualified_name: self.qualified_name.clone(),
            uses: Vec::new(),
        }
    }
}

fn inventory(scan: &Scan) -> Vec<Skill<'_>> {
    scan.items
        .iter()
        .filter_map(|item| {
            if !matches!(
                item.source.class,
                SourceClass::Skill | SourceClass::External
            ) {
                return None;
            }
            let path = item
                .path
                .as_deref()
                .filter(|p| p.file_name() == Some("SKILL.md"))?;
            let folder = path.parent()?.file_name()?;
            let (_, catalog) = item.parts.iter().find(|(part, _)| *part == Part::Catalog)?;
            let metadata: Metadata = crate::infra::frontmatter::parse(catalog).unwrap_or_default();
            let qualified_name = scan.plugin_skills.get(&item.source.id).cloned();
            Some(Skill {
                source: &item.source,
                path,
                folder,
                name: metadata.name.unwrap_or_else(|| folder.to_owned()),
                description: metadata.description.unwrap_or_default(),
                qualified_name,
            })
        })
        .collect()
}

#[derive(PartialEq, Eq)]
enum Exposure {
    Available,
    Unknown,
    Excluded,
}

struct HallState<'a> {
    layout: &'a Layout,
    root_exposed: bool,
    disabled: Option<BTreeSet<String>>,
    profile: Option<crate::domain::context::profile::Resolved>,
    projections: BTreeMap<Utf8PathBuf, Vec<(String, Utf8PathBuf)>>,
}

impl<'a> HallState<'a> {
    fn new(layout: &'a Layout, manifest: &Manifest, cwd: &Utf8Path) -> Self {
        let ambient = std::env::var("IVAR_SESSION_ID").ok();
        let view =
            crate::action::session::env::SessionEnv::resolve_for_agent(cwd, ambient.as_deref())
                .ok()
                .flatten()
                .filter(|env| {
                    env.hall == layout.root()
                        && (cwd.starts_with(&env.view_dir)
                            || ambient.as_deref() == Some(env.session_id.as_str()))
                })
                .and_then(|env| {
                    SessionState::read(&env.view_dir)
                        .ok()
                        .flatten()
                        .map(|state| (env.view_dir, state))
                });
        let profile = view.as_ref().and_then(|(_, state)| {
            super::profile::resolved_for_view(layout, manifest, state.profile.as_deref()).ok()
        });
        Self {
            layout,
            root_exposed: manifest.expose_skills_at_root(),
            disabled: crate::store::skill::read_disabled(layout.root())
                .ok()
                .map(|d| d.disabled),
            profile,
            projections: view.map_or_else(BTreeMap::new, |(view, state)| {
                crate::action::session::repo_skills::verified_projections(
                    &view.join(state.provider.skills_dir()),
                    &view,
                )
            }),
        }
    }
}

fn exposure(
    skill: &Skill<'_>,
    hall: Option<&HallState<'_>>,
    global: Option<&Global>,
    real: Option<&Utf8Path>,
) -> Exposure {
    if let Some(global) = global
        && let Some(id) = real.and_then(|path| {
            [global.layout.skills(), global.layout.all_downloads()]
                .into_iter()
                .find_map(|root| {
                    path.strip_prefix(root)
                        .ok()?
                        .iter()
                        .next()
                        .map(str::to_owned)
                })
        })
        && global.config.disabled.contains(&id)
    {
        return Exposure::Excluded;
    }
    if let Some(hall) = hall
        && skill.source.scope == Scope::Hall
    {
        if hall
            .disabled
            .as_ref()
            .is_some_and(|d| d.contains(skill.folder))
        {
            return Exposure::Excluded;
        }
        if hall.root_exposed
            && Provider::ALL.into_iter().any(|provider| {
                same_file(
                    &hall
                        .layout
                        .root()
                        .join(provider.skills_dir())
                        .join(skill.folder)
                        .join("SKILL.md"),
                    real,
                )
            })
        {
            return Exposure::Available;
        }
        if hall
            .profile
            .as_ref()
            .and_then(|p| p.skills.as_ref())
            .is_some_and(|filter| !filter.value.admits(skill.folder))
        {
            return Exposure::Excluded;
        }
    }
    Exposure::Unknown
}

fn same_file(path: &Utf8Path, real: Option<&Utf8Path>) -> bool {
    real.is_some_and(|real| fs::canonicalize(path).is_ok_and(|path| path == real))
}

fn unique_repo(labels: &BTreeSet<String>) -> Option<&String> {
    labels.first().filter(|_| labels.len() == 1)
}

fn observed_repos(
    layout: &Layout,
    index: &UsageIndex<'_>,
) -> Option<BTreeMap<String, BTreeSet<String>>> {
    let path = layout.memory_db();
    if !path.is_file() {
        return None;
    }
    let ReadOnlyOpen::Current(conn) = open_current_read_only(path.as_std_path()).ok()? else {
        return None;
    };
    let now = crate::infra::clock::now_epoch_secs().max(0).unsigned_abs();
    let cutoff = cutoff_before(now, SESSION_RETENTION_DAYS);
    let mut found = BTreeMap::<String, BTreeSet<String>>::new();
    observations::visit_retained_tool_repos(&conn, &cutoff, |repo, importance, body| {
        if let Some(id) = index.direct_skill(importance, body) {
            let labels = found.entry(id).or_default();
            if !repo.is_empty() {
                labels.insert(repo.to_owned());
            }
        }
    })
    .ok()?;
    Some(found)
}
