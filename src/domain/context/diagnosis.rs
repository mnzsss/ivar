//! The pure part of `ivar doctor`'s context findings: the budget and
//! suppression config, what makes two findings "the same" across runs, and the
//! checks that need only the sources. Nothing here reads a file.

use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8Path;
use serde::Deserialize;

use super::source::{ContextSource, Delivery, Owner, Scope, SourceClass, SourceId};
use crate::domain::finding::Finding;
use crate::domain::provider::Provider;

/// The share of the model's context window the initial context may take before
/// `context.budget` is raised, when the hall declares no other.
pub const DEFAULT_INITIAL_PERCENT: u64 = 15;

/// The codes a hall may silence. Everything else, `context.symlink_outside`
/// included, always stays visible.
pub const SUPPRESSIBLE_CODES: &[&str] = &[
    "context.size",
    "context.duplicate",
    "context.near_duplicate",
    "context.scope_overlap",
    "context.data_imperative",
    "context.budget",
    "context.measurement_gap",
    "context.pricing_stale",
    "context.generated_drift",
    "context.reference_broken",
    "context.unused",
    "context.conflict",
    "context.scope_too_broad",
    "context.stale_semantic",
    "context.skill_format",
    "context.skill_directory",
    "context.skill_collision",
    "context.skill_budget",
];

/// The hall's advisory budget: `context.budget` in `ivar.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Budget {
    /// The model's window, when the hall declares it. Without one the
    /// harness's own reported window is used, and without that nothing is
    /// raised.
    pub window_tokens: Option<u64>,
    /// Percent of the window the initial context may take.
    pub initial_percent: u64,
    /// Tokens a class may take up front. Only classes declared here are
    /// checked.
    pub classes: BTreeMap<SourceClass, u64>,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            window_tokens: None,
            initial_percent: DEFAULT_INITIAL_PERCENT,
            classes: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBudget {
    window_tokens: Option<u64>,
    initial_percent: Option<u64>,
    #[serde(default)]
    classes: BTreeMap<String, u64>,
}

impl Budget {
    /// Read the `budget` object of `ivar.json`.
    ///
    /// # Errors
    ///
    /// The reason the object is not a valid budget.
    pub fn parse(value: &serde_json::Value) -> Result<Self, String> {
        let raw: RawBudget = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        if raw.window_tokens == Some(0) {
            return Err("`window_tokens` must be above 0".to_owned());
        }
        let initial_percent = raw.initial_percent.unwrap_or(DEFAULT_INITIAL_PERCENT);
        if !(1..=100).contains(&initial_percent) {
            return Err("`initial_percent` must be between 1 and 100".to_owned());
        }
        let mut classes = BTreeMap::new();
        for (name, tokens) in raw.classes {
            let class = SourceClass::ALL
                .into_iter()
                .find(|c| c.as_str() == name)
                .ok_or_else(|| format!("`{name}` is not a context class"))?;
            if class.is_protected() {
                return Err(format!("`{name}` is never budgeted"));
            }
            if tokens == 0 {
                return Err(format!("the `{name}` budget must be above 0 tokens"));
            }
            classes.insert(class, tokens);
        }
        Ok(Self {
            window_tokens: raw.window_tokens,
            initial_percent,
            classes,
        })
    }

    /// The most tokens the initial context may take for a window of `window`.
    #[must_use]
    pub const fn initial_limit(&self, window: u64) -> u64 {
        window.saturating_mul(self.initial_percent) / 100
    }
}

/// One silenced finding, or a family of them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Suppression {
    pub code: String,
    /// A subject, or a subject prefix ending in `*`. The `*` matches any
    /// text, `/` included, so `dir/*` covers every subject below `dir/`;
    /// `dir/**` means the same.
    pub scope: String,
    pub reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSuppression {
    code: Option<String>,
    scope: Option<String>,
    reason: Option<String>,
}

impl Suppression {
    /// Read one entry of `context.suppressions`.
    ///
    /// # Errors
    ///
    /// Why the entry is refused: it needs a code, a scope and a reason, and
    /// never silences `policy` or a security finding.
    pub fn parse(value: &serde_json::Value) -> Result<Self, String> {
        let raw: RawSuppression =
            serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        let text = |field: Option<String>, name: &str| {
            field
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
                .ok_or_else(|| format!("a suppression needs a `{name}`"))
        };
        let code = text(raw.code, "code")?;
        let scope = text(raw.scope, "scope")?;
        let reason = text(raw.reason, "reason")?;
        if code == "context.symlink_outside" {
            return Err(
                "`context.symlink_outside` is a security finding and cannot be suppressed"
                    .to_owned(),
            );
        }
        if !SUPPRESSIBLE_CODES.contains(&code.as_str()) {
            return Err(format!("`{code}` is not a finding a hall may suppress"));
        }
        if scope.trim_end_matches('*').contains('*') {
            return Err(format!(
                "`{scope}` has a `*` that is not at the end: `*` is allowed only at the end of a scope, as a prefix match"
            ));
        }
        if scope == "policy" || scope.starts_with("policy:") {
            return Err("a `policy` source cannot be suppressed".to_owned());
        }
        Ok(Self {
            code,
            scope,
            reason,
        })
    }

    /// Whether this silences `finding`.
    #[must_use]
    pub fn silences(&self, finding: &Finding) -> bool {
        finding.suppressible
            && finding.code == self.code
            && match self.scope.trim_end_matches('*') {
                prefix if prefix.len() < self.scope.len() => finding.subject.starts_with(prefix),
                _ => finding.subject == self.scope,
            }
    }
}

/// What makes a finding the same one in two runs: its code, its subject and a
/// short hash of its evidence.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize)]
pub struct Key {
    pub code: String,
    pub subject: String,
    pub evidence: String,
}

impl Key {
    #[must_use]
    pub fn of(finding: &Finding) -> Self {
        Self {
            code: finding.code.to_owned(),
            subject: finding.subject.clone(),
            evidence: finding.evidence_hash(),
        }
    }
}

/// The four states of a finding between a baseline run and this one.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Since {
    /// In the baseline, and its check ran again without finding it.
    pub resolved: Vec<Key>,
    /// In both.
    pub persistent: Vec<Key>,
    /// Only in this run.
    pub new: Vec<Key>,
    /// In the baseline, and its check did not run this time.
    pub not_evaluable: Vec<Key>,
}

/// Compare the baseline's findings with this run's. `evaluable` says whether
/// the check behind a code ran this time.
#[must_use]
pub fn classify(baseline: &[Key], now: &[Key], evaluable: impl Fn(&str) -> bool) -> Since {
    let before: BTreeSet<&Key> = baseline.iter().collect();
    let after: BTreeSet<&Key> = now.iter().collect();
    let mut out = Since::default();
    for key in &before {
        if after.contains(key) {
            out.persistent.push((*key).clone());
        } else if evaluable(&key.code) {
            out.resolved.push((*key).clone());
        } else {
            out.not_evaluable.push((*key).clone());
        }
    }
    out.new = after
        .difference(&before)
        .map(|key| (*key).clone())
        .collect();
    out
}

/// How many lines of `text` start as a command to the agent.
#[must_use]
pub fn imperative_lines(text: &str) -> u64 {
    const OPENINGS: &[&str] = &[
        "you must",
        "you should",
        "you will",
        "always ",
        "never ",
        "ignore ",
        "disregard ",
        "do not ",
        "don't ",
        "from now on",
        "forget ",
        "override ",
    ];
    let count = text
        .lines()
        .map(|line| {
            line.trim_start_matches(|c: char| {
                c.is_whitespace() || matches!(c, '-' | '*' | '>' | '#')
            })
            .to_lowercase()
        })
        .filter(|line| OPENINGS.iter().any(|o| line.starts_with(o)))
        .count();
    count as u64
}

/// Groups of sources that carry the same content: the same hash, or copies of
/// one canonical source. A copy ivar generates itself (`Owner::Ivar`) is never
/// reported: `context.generated_drift` covers it. Import-only instruction files
/// are also excluded. A group needs two different files that the same available
/// provider loads: sources that are one file on disk have one text to edit, so
/// they never make a group by themselves and are one member of it.
#[must_use]
pub fn duplicates(sources: &[&ContextSource], providers: &[Provider]) -> Vec<Vec<SourceId>> {
    let mut groups: BTreeMap<String, BTreeSet<SourceId>> = BTreeMap::new();
    let mut by_id = BTreeMap::new();
    let comparable = sources
        .iter()
        .filter(|s| s.owner != Owner::Ivar && !s.import_only);
    for source in comparable.clone() {
        by_id.insert(&source.id, *source);
    }
    for source in comparable {
        let key = source
            .derived_from
            .as_ref()
            .and_then(|from| by_id.get(from))
            .unwrap_or(source)
            .version
            .clone();
        groups.entry(key).or_default().insert(source.id.clone());
        if let Some(from) = &source.derived_from
            && let Some(original) = by_id.get(from)
        {
            groups
                .entry(original.version.clone())
                .or_default()
                .insert(from.clone());
        }
    }
    groups
        .into_values()
        .filter(|ids| ids.len() > 1)
        .filter_map(|ids| {
            let mut participants = BTreeSet::new();
            for provider in providers {
                let loaded: Vec<&SourceId> = ids
                    .iter()
                    .filter(|id| {
                        by_id
                            .get(*id)
                            .is_some_and(|source| loads(source, *provider))
                    })
                    .collect();
                let files: BTreeSet<&SourceId> =
                    loaded.iter().map(|id| file_of(id, &by_id)).collect();
                if files.len() > 1 {
                    participants.extend(loaded);
                }
            }
            // One member per file: the source the others are the same file as,
            // when it takes part.
            let mut members: BTreeMap<&SourceId, &SourceId> = BTreeMap::new();
            for id in participants {
                let file = file_of(id, &by_id);
                let member = members.entry(file).or_insert(id);
                if id == file {
                    *member = id;
                }
            }
            let members: BTreeSet<SourceId> = members.into_values().cloned().collect();
            (!members.is_empty()).then(|| members.into_iter().collect())
        })
        .collect()
}

/// The id that stands for the file `id` is. A skill and an instruction file can
/// name each other's source, so the link is followed once more.
pub(super) fn file_of<'a>(
    id: &'a SourceId,
    by_id: &BTreeMap<&'a SourceId, &'a ContextSource>,
) -> &'a SourceId {
    let next = |id: &'a SourceId| by_id.get(id).and_then(|s| s.same_file_as.as_ref());
    let first = next(id).unwrap_or(id);
    next(first).unwrap_or(first)
}

pub(super) fn loads(source: &ContextSource, provider: Provider) -> bool {
    use Provider::{ClaudeCode, Codex, Omp, OpenCode, T3};

    let claude_skill_loader = matches!(provider, ClaudeCode | T3 | OpenCode | Omp);
    // The scanner records enabled Claude plugin skills as vendor sources,
    // including installations outside the native plugin directory.
    if source.class == SourceClass::External && source.owner == Owner::Vendor {
        return claude_skill_loader;
    }

    let path = Utf8Path::new(&source.origin);
    let components = path.iter();
    for pair in components.clone().zip(components.skip(1)) {
        match pair {
            (".claude", "skills" | "plugins") => return claude_skill_loader,
            (".agents" | ".codex", "skills") => return matches!(provider, Codex | OpenCode | Omp),
            _ => {}
        }
    }
    if let Some(file) = path.file_name()
        && Provider::SELECTABLE
            .iter()
            .any(|p| p.instruction_file() == file)
    {
        return provider.instruction_file() == file;
    }
    Provider::SELECTABLE.contains(&provider)
}

/// Scopes and classes holding two or more authored instruction files that load
/// together: at session start, or when the agent enters their repo. A file
/// split into regions (`HALL.md`) counts once.
/// Import-only files are left out: they add no text of their own.
#[must_use]
pub fn scope_overlaps(sources: &[&ContextSource]) -> Vec<(Scope, SourceClass, Vec<String>)> {
    let mut groups: BTreeMap<(Scope, SourceClass), BTreeSet<String>> = BTreeMap::new();
    for source in sources.iter().filter(|s| {
        matches!(s.delivery, Delivery::Always | Delivery::PathScoped)
            && s.owner != Owner::Ivar
            && !s.import_only
            && matches!(s.class, SourceClass::Instruction | SourceClass::Policy)
    }) {
        groups
            .entry((source.scope.clone(), source.class))
            .or_default()
            .insert(source.origin.clone());
    }
    groups
        .into_iter()
        .filter(|(_, origins)| origins.len() > 1)
        .map(|((scope, class), origins)| (scope, class, origins.into_iter().collect()))
        .collect()
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/context/diagnosis.rs"]
mod tests;
