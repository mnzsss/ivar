//! Read-only suggestions for a single plan packet.

use std::collections::{BTreeMap, BTreeSet};
use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};

use super::inspect::DEFAULT_MODEL;
use super::{scan, task_sources};
use crate::action::{Ctx, discover_hall, read_manifest};
use crate::domain::context::{
    Part, Scope, SourceClass, TokenRange, classify_hall, content_hash, diagnosis::Budget, root_file,
};
use crate::domain::feature::Feature;
use crate::domain::name::FeatureName;
use crate::domain::plan_lint::{context_entries, task_paths};
use crate::error::{Failure, Outcome, Report, WriteHuman};
use crate::infra::{fs, tokenize};
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

mod memories;
mod related;
mod scope;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuggestInput {
    pub feature: String,
    pub task: String,
}

#[derive(Debug, Serialize)]
pub struct SuggestReport {
    pub feature: FeatureName,
    pub task: String,
    pub candidates: Vec<Candidate>,
    pub notes: Vec<Note>,
    pub budget_tokens: Option<u64>,
    pub required_tokens: TokenRange,
    pub required_excess_tokens: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct Candidate {
    pub id: String,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub aliases: BTreeSet<String>,
    pub origins: BTreeSet<String>,
    pub scopes: BTreeSet<String>,
    pub reasons: BTreeSet<String>,
    pub required: bool,
    pub status: &'static str,
    pub bytes: Option<u64>,
    pub tokens: Option<TokenRange>,
    #[serde(skip)]
    hash: Option<String>,
    /// The whole cost of an `available` skill, for a packet that includes it.
    #[serde(skip)]
    whole: Option<(u64, TokenRange)>,
}

#[derive(Debug, Serialize)]
pub struct Note {
    pub origin: String,
    pub reason: String,
    pub status: &'static str,
}

impl SuggestReport {
    fn note(&mut self, origin: impl Into<String>, status: &'static str, reason: impl Into<String>) {
        self.notes.push(Note {
            origin: origin.into(),
            reason: reason.into(),
            status,
        });
    }

    fn add(&mut self, item: Candidate) {
        if let Some(existing) = self.candidates.iter_mut().find(|existing| {
            existing.hash == item.hash
                && (existing.id == item.id
                    || (item.required
                        && existing.required
                        && item.hash.is_some()
                        && existing.scopes == item.scopes
                        && existing.id.starts_with("instruction:")
                        && item.id.starts_with("instruction:")))
        }) {
            if existing.id != item.id {
                existing.aliases.insert(item.id);
            }
            existing.aliases.extend(item.aliases);
            existing.origins.extend(item.origins);
            existing.scopes.extend(item.scopes);
            existing.reasons.extend(item.reasons);
            existing.required |= item.required;
            if item.status == "ambiguous" {
                existing.status = item.status;
            }
        } else {
            self.candidates.push(item);
        }
    }
}

impl Candidate {
    fn new(
        id: String,
        origin: String,
        scope: String,
        reason: String,
        required: bool,
        text: Option<&str>,
    ) -> Self {
        let cost = text.map(|text| tokenize::estimate(DEFAULT_MODEL, text));
        Self {
            id,
            aliases: BTreeSet::new(),
            origins: [origin].into(),
            scopes: [scope].into(),
            reasons: [reason].into(),
            required,
            status: "included",
            bytes: cost.as_ref().map(|cost| cost.bytes),
            tokens: cost.map(|cost| TokenRange {
                min: cost.min,
                max: cost.max,
            }),
            hash: text.map(|text| content_hash(text.as_bytes())),
            whole: None,
        }
    }
}

/// Propose context for the named task.
///
/// # Errors
/// Returns a failure when the hall, feature, task, or its plan cannot be read.
pub fn suggest(ctx: &Ctx, input: SuggestInput) -> Outcome<SuggestReport> {
    let layout = discover_hall(ctx)?;
    for_layout(&layout, input).map(Report::new)
}

#[allow(clippy::too_many_lines)]
pub(crate) fn for_layout(layout: &Layout, input: SuggestInput) -> Result<SuggestReport, Failure> {
    let name = FeatureName::new(input.feature)?;
    let feature = Feature::read(layout, &name)?.ok_or_else(|| {
        Failure::blocked(
            "context.feature_missing",
            format!("feature `{name}` does not exist"),
        )
    })?;
    let dir = layout.plan_dir(&name);
    let (file, packet) = read_task(layout, &dir, input.task)?;
    let manifest = read_manifest(layout)?;
    let roots = task_sources::roots(layout, &feature)?;
    let declared = crate::action::plan::plan_declared_repos(layout, &name)?;
    let mut report = SuggestReport {
        feature: name,
        task: file,
        candidates: Vec::new(),
        notes: Vec::new(),
        budget_tokens: None,
        required_tokens: TokenRange::ZERO,
        required_excess_tokens: None,
    };

    if !dir.join("plan.md").is_file() {
        report.note("plan.md", "unavailable", "The feature plan is absent");
    } else if !declared.is_empty() {
        let repos = declared
            .iter()
            .map(crate::domain::name::RepoName::as_str)
            .collect::<Vec<_>>();
        report.note(
            "plan.md",
            "used",
            format!("The plan declares repositories {}", repos.join(", ")),
        );
    }
    let scan = scan::walk(
        layout,
        &roots
            .iter()
            .map(|(r, p)| (r.clone(), p.clone()))
            .collect::<Vec<_>>(),
        None,
    );
    for item in scan
        .items
        .iter()
        .filter(|item| item.source.class == SourceClass::Policy)
    {
        report.add(inventory_candidate(
            item,
            true,
            "Hall policy applies to every task",
        ));
    }
    if !layout.hall_instructions().is_file() {
        report.note("HALL.md", "unavailable", "Hall policy file is absent");
    }
    for failure in &scan.exclusions {
        let path = Utf8Path::new(&failure.path);
        let origin = if path.is_absolute() {
            path.strip_prefix(layout.root()).map_or_else(
                |_| path.file_name().unwrap_or("inventory source"),
                Utf8Path::as_str,
            )
        } else {
            path.as_str()
        };
        report.note(origin, "unavailable", failure.why.as_str());
    }
    for import in &scan.broken_imports {
        report.note(
            &import.origin,
            "unavailable",
            format!("Instruction import {} is missing", import.target),
        );
    }
    let hall = task_sources::confined(layout.root(), "HALL.md").and_then(|path| file_text(&path));
    required_hall_aliases(&mut report, &scan, hall.as_deref());
    let paths = scope::resolve(
        &mut report,
        &feature,
        &roots,
        &declared,
        task_paths(&packet),
    );
    scope::instructions(&mut report, &roots, &paths);
    let entries = context_entries(&packet);
    hall_instructions(
        &mut report,
        layout,
        &manifest,
        &scan,
        &entries,
        hall.as_deref(),
    );
    related::memory(&mut report, layout, &paths, &packet);
    related::graph(&mut report, layout, &roots, &paths);
    skills(&mut report, &scan.items, &paths);
    apply_packet_entries(&mut report, entries);
    apply_budget(&mut report, &manifest);
    memories::allocate(&mut report);
    Ok(report)
}

pub(super) fn read_task(
    layout: &Layout,
    dir: &Utf8Path,
    task: String,
) -> Result<(String, String), Failure> {
    let file = if task.ends_with(".md") {
        task
    } else {
        format!("{task}.md")
    };
    let tasks = dir.join("tasks");
    let packet = tasks
        .strip_prefix(layout.root())
        .ok()
        .filter(|_| !file.contains('/'))
        .and_then(|rel| task_sources::confined(layout.root(), rel.join(&file).as_str()))
        .filter(|path| fs::canonicalize(&tasks).is_ok_and(|tasks| path.starts_with(tasks)))
        .and_then(|path| file_text(&path))
        .ok_or_else(|| {
            Failure::blocked(
                "context.task_missing",
                "the named task packet could not be read",
            )
        })?;
    Ok((file, packet))
}

fn apply_packet_entries(report: &mut SuggestReport, entries: Vec<(String, String, String)>) {
    for (kind, id, why) in entries {
        if kind != "exclude" && kind != "include" {
            continue;
        }
        let mut required = false;
        for item in report.candidates.iter_mut().filter(|item| {
            item.id == id
                || item.aliases.contains(&id)
                || item.id.split_once("#L").is_some_and(|(base, _)| base == id)
        }) {
            if kind == "include" {
                // Never overrides an exclusion of the same source.
                if item.status == "available"
                    && let Some((bytes, tokens)) = item.whole
                {
                    item.status = "included";
                    item.bytes = Some(bytes);
                    item.tokens = Some(tokens);
                    item.reasons
                        .insert(format!("Task packet includes this source: {why}"));
                    item.origins.insert(report.task.clone());
                }
            } else if item.required {
                required = true;
            } else {
                item.status = "excluded";
                item.reasons
                    .insert(format!("Task packet excludes this source: {why}"));
                item.origins.insert(report.task.clone());
            }
        }
        if required {
            report.note(
                report.task.clone(),
                "included",
                format!("{id} is required despite the packet exclusion"),
            );
        }
    }
}

fn apply_budget(report: &mut SuggestReport, manifest: &Manifest) {
    let budget = match manifest.context_budget().map(Budget::parse).transpose() {
        Ok(budget) => budget.unwrap_or_default(),
        Err(reason) => {
            report.note("ivar.json context.budget", "unavailable", reason);
            Budget::default()
        }
    };
    report.budget_tokens = budget
        .window_tokens
        .map(|window| budget.initial_limit(window));
    report.required_tokens = report
        .candidates
        .iter()
        .filter(|item| item.required)
        .filter_map(|item| item.tokens)
        .fold(TokenRange::ZERO, TokenRange::plus);
    report.required_excess_tokens = report
        .budget_tokens
        .map(|limit| report.required_tokens.max.saturating_sub(limit));
    if let Some(excess) = report.required_excess_tokens.filter(|excess| *excess > 0) {
        report.note(
            "ivar.json context.budget",
            "advisory",
            format!("Required context may exceed the budget by {excess} tokens"),
        );
    } else if report.budget_tokens.is_none() {
        report.note(
            "ivar.json context.budget",
            "unavailable",
            "No model context window is declared",
        );
    }
}

fn required_hall_aliases(report: &mut SuggestReport, scan: &scan::Scan, hall: Option<&str>) {
    let generated = hall.and_then(|text| match root_file::root_file(text) {
        root_file::RootFile::Generated(text) => Some(text),
        _ => None,
    });
    // What `HALL.md` imports is no alias: `hall_instructions` answers for it.
    for item in scan.items.iter().filter(|item| {
        item.source.class == SourceClass::Instruction
            && item.source.scope == Scope::Hall
            && item.source.origin != "HALL.md"
            && !scan.hall_imports.contains_key(&item.source.id)
    }) {
        let text = item.parts.first().map(|(_, text)| text.as_str());
        if text == hall || text == generated.as_deref() {
            continue;
        }
        report.add(inventory_candidate(
            item,
            true,
            "Hall root instructions apply to every task",
        ));
    }
}

fn hall_instructions(
    report: &mut SuggestReport,
    layout: &Layout,
    manifest: &Manifest,
    scan: &scan::Scan,
    entries: &[(String, String, String)],
    hall: Option<&str>,
) {
    let profile = entries
        .iter()
        .find(|(kind, _, _)| kind == "profile")
        .map(|(_, name, _)| name.as_str())
        .filter(|name| *name != "none");
    let deferrals = match super::profile::resolved_for_view(layout, manifest, profile) {
        Ok(resolved) => resolved.on_demand,
        Err(_) => {
            report.note(
                report.task.clone(),
                "unavailable",
                "The packet's context profile could not be resolved",
            );
            Vec::new()
        }
    };
    let decisions = deferrals
        .iter()
        .map(|tracked| &tracked.value)
        .collect::<Vec<_>>();
    let applied =
        hall.map(|text| crate::domain::context::deferral::apply("HALL.md", text, &decisions));
    let stubs = applied.as_ref().map_or(&[][..], |applied| &applied.stubs);
    let origin = format!("context profile {}", profile.unwrap_or("all"));
    for item in scan.items.iter().filter(|item| {
        item.source.class == SourceClass::Instruction
            && item.source.scope == Scope::Hall
            && item.source.origin == "HALL.md"
    }) {
        let mut candidate =
            inventory_candidate(item, false, "Hall instructions are available to this task");
        if let Some(stub) = stubs.iter().find(|stub| stub.id == candidate.id) {
            candidate.status = "deferred";
            candidate.origins.insert(origin.clone());
            candidate.reasons.insert(stub.reason.clone());
        }
        report.add(candidate);
    }
    // An imported file follows the `@` lines that reach it. One in a policy
    // region is in the hall root file, so it loads for every task; otherwise
    // it is loaded unless every such line is behind a stub.
    let regions = hall.map(classify_hall).unwrap_or_default();
    let in_policy = |line: usize| {
        regions.iter().any(|region| {
            region.class == SourceClass::Policy
                && region.lines.start <= line
                && line <= region.lines.end
        })
    };
    let stub_at = |line: usize| {
        stubs
            .iter()
            .find(|stub| stub.lines.start <= line && line <= stub.lines.end)
    };
    for item in &scan.items {
        let Some(lines) = scan.hall_imports.get(&item.source.id) else {
            continue;
        };
        let required = lines.iter().any(|line| in_policy(*line));
        let reason = if required {
            "Hall policy imports this file"
        } else {
            "Hall instructions import this file"
        };
        let mut candidate = inventory_candidate(item, required, reason);
        if lines.iter().all(|line| stub_at(*line).is_some()) {
            candidate.status = "deferred";
            candidate.origins.insert(origin.clone());
            candidate.reasons.extend(
                lines
                    .iter()
                    .filter_map(|line| stub_at(*line))
                    .map(|stub| stub.reason.clone()),
            );
        }
        report.add(candidate);
    }
}

fn inventory_candidate(item: &scan::Item, required: bool, reason: &str) -> Candidate {
    let text: String = item.parts.iter().map(|(_, text)| text.as_str()).collect();
    Candidate::new(
        item.source.id.to_string(),
        item.source.origin.clone(),
        item.source.scope.to_string(),
        reason.to_owned(),
        required,
        Some(&text),
    )
}

type Roots = BTreeMap<String, Utf8PathBuf>;

struct TaskPath {
    repo: String,
    path: String,
    ambiguous: bool,
}

fn skills(report: &mut SuggestReport, items: &[scan::Item], paths: &[TaskPath]) {
    for item in items
        .iter()
        .filter(|item| item.source.class == SourceClass::Skill)
    {
        let applicable = match &item.source.scope {
            Scope::Hall => true,
            Scope::Repo(repo) => paths.iter().any(|path| path.repo == *repo),
            _ => false,
        };
        if !applicable {
            report.note(
                &item.source.origin,
                "excluded",
                "Skill is outside the resolved task scope",
            );
            continue;
        }
        let mut candidate =
            inventory_candidate(item, false, "Skill is available in the task's scope");
        // Only the catalog entry is loaded until the packet names the skill.
        let catalog: String = item
            .parts
            .iter()
            .filter(|(part, _)| *part == Part::Catalog)
            .map(|(_, text)| text.as_str())
            .collect();
        let cost = tokenize::estimate(DEFAULT_MODEL, &catalog);
        candidate.whole = candidate.bytes.zip(candidate.tokens);
        candidate.status = "available";
        candidate.bytes = Some(cost.bytes);
        candidate.tokens = Some(TokenRange {
            min: cost.min,
            max: cost.max,
        });
        if let Some(existing) = report.candidates.iter_mut().find(|existing| {
            item.source
                .derived_from
                .as_ref()
                .is_some_and(|id| existing.id == id.as_str())
                && existing.hash == candidate.hash
                && existing.scopes == candidate.scopes
        }) {
            existing.aliases.insert(candidate.id);
            existing.origins.extend(candidate.origins);
        } else {
            report.add(candidate);
        }
    }
}

fn file_text(path: &Utf8Path) -> Option<String> {
    let meta = fs::stat(path).ok().flatten()?;
    if !meta.is_file() || meta.len() > scan::MAX_FILE_BYTES {
        return None;
    }
    fs::read_text(path).ok().flatten()
}

impl WriteHuman for SuggestReport {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(w, "Context suggestions for {}/{}", self.feature, self.task)?;
        for item in &self.candidates {
            let cost = match (item.bytes, item.tokens) {
                (Some(bytes), Some(tokens)) => {
                    format!("{bytes} bytes, {}-{} tokens", tokens.min, tokens.max)
                }
                _ => "cost unavailable".to_owned(),
            };
            writeln!(
                w,
                "{} [{}{}, {cost}] {} ({})",
                item.id,
                item.status,
                if item.required { ", required" } else { "" },
                item.reasons.iter().cloned().collect::<Vec<_>>().join(", "),
                item.origins.iter().cloned().collect::<Vec<_>>().join(", ")
            )?;
        }
        if let Some(limit) = self.budget_tokens {
            writeln!(
                w,
                "Advisory budget {limit} tokens, required context {}-{} tokens",
                self.required_tokens.min, self.required_tokens.max
            )?;
        }
        for note in &self.notes {
            writeln!(w, "{} [{}] {}", note.origin, note.status, note.reason)?;
        }
        Ok(())
    }
}
