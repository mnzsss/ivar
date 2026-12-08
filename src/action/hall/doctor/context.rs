//! The deterministic `context.*` findings: what ivar can say about the agent
//! context from sizes, hashes, references and config, never from meaning.
//!
//! Each finding carries numbers and ids, never content; its message states the
//! impact and its fix names a command to verify it when there is one. Budgets
//! are advisory, and no finding here changes a file.

use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8PathBuf;

use crate::action::Ctx;
use crate::action::context::capabilities::{self, ContextCapabilities};
use crate::action::context::inspect::{DoctorScan, scan_for_doctor};
use crate::domain::context::diagnosis::{self, Budget, Suppression};
use crate::domain::context::{
    ContextSource, Delivery, Entry, ObservabilityState, Part, SourceClass, Trust, counted_entries,
};
use crate::domain::finding::{Evidence, EvidenceMethod, Finding, Severity};
use crate::domain::provider::Provider;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::memory::db::{ReadOnlyOpen, open_current_read_only};
use crate::store::memory::telemetry;

/// The share of a provider's instruction limit from which a file is flagged
/// before it is truncated.
const NEAR_LIMIT_PERCENT: u64 = 80;

/// Codes of the checks that generate files from `ivar.json`: when one of them
/// reports, a session reads context that does not match the hall.
const DRIFT_CODES: &[&str] = &[
    "instructions.managed_block_stale",
    "instructions.alias_regular",
    "instructions.alias_wrong_target",
    "instructions.alias_broken",
    "provider.skill_stale",
    "provider.skill_modified",
    "provider.command_stale",
    "provider.command_modified",
    "mcp.provider_config_stale",
];

/// What the context checks found and what they could not check.
pub(super) struct Evaluation {
    pub findings: Vec<Finding>,
    /// Whether the checks that need the inventory ran.
    pub inventory_ran: bool,
}

/// Run every context check. `existing` holds what the rest of `doctor` found,
/// from which the generated-file drift is read.
pub(super) fn evaluate(
    ctx: &Ctx,
    layout: &Layout,
    manifest: &Manifest,
    existing: &[Finding],
    now_epoch_secs: u64,
) -> Evaluation {
    let mut evaluation = evaluate_checks(ctx, layout, manifest, existing, now_epoch_secs);
    for finding in &mut evaluation.findings {
        if finding.code.starts_with("context.") && !is_policy(finding) {
            finding.suppressible = !NOT_SUPPRESSIBLE.contains(&finding.code);
        }
    }
    evaluation
}

fn evaluate_checks(
    ctx: &Ctx,
    layout: &Layout,
    manifest: &Manifest,
    existing: &[Finding],
    now_epoch_secs: u64,
) -> Evaluation {
    let mut findings = Vec::new();
    findings.extend(super::memory::pricing_diagnosis(
        manifest.context_telemetry(),
        now_epoch_secs,
    ));
    findings.extend(generated_drift(existing));
    let budget = match manifest.context_budget().map(Budget::parse) {
        None => Budget::default(),
        Some(Ok(budget)) => budget,
        Some(Err(reason)) => {
            findings.push(
                Finding::new(
                    "context.budget_invalid",
                    "ivar.json context.budget",
                    format!("the context budget is ignored because it is invalid: {reason}"),
                    "Fix `context.budget` in `ivar.json`.",
                )
                .with_command("ivar doctor"),
            );
            Budget::default()
        }
    };
    let capabilities: Vec<ContextCapabilities> = manifest
        .providers()
        .available()
        .iter()
        .copied()
        .filter(|p| capabilities::supports_context(*p))
        .flat_map(capabilities::for_provider)
        .collect();
    if capabilities.is_empty() {
        return Evaluation {
            findings,
            inventory_ran: false,
        };
    }
    let home = std::env::var("HOME").ok().map(Utf8PathBuf::from);
    let Ok(scan) = scan_for_doctor(ctx, layout, home) else {
        return Evaluation {
            findings,
            inventory_ran: false,
        };
    };
    let inventory = Inventory::new(&scan);
    findings.extend(inventory.size(&capabilities));
    findings.extend(inventory.duplicates());
    findings.extend(inventory.overlaps());
    findings.extend(inventory.references(&scan));
    findings.extend(inventory.outside(&scan));
    findings.extend(inventory.data_imperative(&scan));
    findings.extend(inventory.gaps());
    findings.extend(inventory.budget(&budget, window(layout)));
    findings.extend(memory_references(layout));
    Evaluation {
        findings,
        inventory_ran: true,
    }
}

/// Codes of the findings the user may never silence.
const NOT_SUPPRESSIBLE: &[&str] = &[
    "context.symlink_outside",
    "context.budget_invalid",
    "context.suppression_invalid",
];

fn is_policy(finding: &Finding) -> bool {
    finding.subject.starts_with("policy:")
}

/// Silence what `suppressions` name. Returns the entries refused as findings,
/// and the findings that were silenced.
pub(super) fn suppress(
    manifest: &Manifest,
    findings: &mut Vec<Finding>,
) -> Vec<(Suppression, Finding)> {
    let mut valid = Vec::new();
    for (index, entry) in manifest.context_suppressions().iter().enumerate() {
        match Suppression::parse(entry) {
            Ok(suppression) => valid.push(suppression),
            Err(reason) => findings.push(Finding::new(
                "context.suppression_invalid",
                format!("ivar.json context.suppressions[{index}]"),
                format!("the suppression is ignored and its finding stays visible: {reason}"),
                "Give it a `code`, a `scope` and a `reason`, or remove it from `ivar.json`.",
            )),
        }
    }
    let mut silenced = Vec::new();
    let all = std::mem::take(findings);
    for finding in all {
        match valid.iter().find(|s| s.silences(&finding)) {
            Some(suppression) => silenced.push((suppression.clone(), finding)),
            None => findings.push(finding),
        }
    }
    silenced
}

/// The model window the budget is measured against: the hall's, else the one
/// the harness last reported. `None` raises nothing.
fn window(layout: &Layout) -> Option<u64> {
    let path = layout.memory_db();
    if !path.exists() {
        return None;
    }
    let Ok(ReadOnlyOpen::Current(conn)) = open_current_read_only(path.as_std_path()) else {
        return None;
    };
    telemetry::latest_context_window(&conn).ok().flatten()
}

/// One finding for the generated files that no longer match the hall. It reads
/// what the existing checks found; it does not look at the files again.
fn generated_drift(existing: &[Finding]) -> Option<Finding> {
    let drifted: Vec<&Finding> = existing
        .iter()
        .filter(|f| DRIFT_CODES.contains(&f.code))
        .collect();
    if drifted.is_empty() {
        return None;
    }
    let codes: BTreeSet<String> = drifted.iter().map(|f| f.code.to_owned()).collect();
    Some(
        Finding::new(
            "context.generated_drift",
            "generated files",
            format!(
                "{} files ivar generates differ from what the hall declares, so sessions read context that does not match `ivar.json`",
                drifted.len()
            ),
            "Run `ivar sync` to regenerate them, or review a file you edited on purpose.",
        )
        .with_command("ivar sync")
        .with_evidence(Evidence::new(
            EvidenceMethod::Exact,
            [("files", drifted.len() as u64)],
            codes,
        )),
    )
}

/// The memory pages' broken links and citations, from `memory lint`.
fn memory_references(layout: &Layout) -> Vec<Finding> {
    crate::action::memory::lint::reference_issues(layout)
        .into_iter()
        .filter(|issue| matches!(issue.code, "lint.link_broken" | "lint.anchor_broken"))
        .map(|issue| {
            Finding::new(
                "context.reference_broken",
                format!("memory:{}", issue.subject),
                format!(
                    "a memory page cites something that is gone, so the brief can point an agent at it: {}",
                    issue.message
                ),
                "Fix or remove the citation.",
            )
            .with_command("ivar memory lint")
            .with_evidence(Evidence::new(
                EvidenceMethod::Exact,
                [("references", 1)],
                [issue.subject],
            ))
        })
        .collect()
}

/// The counted inventory the checks read.
struct Inventory<'a> {
    entries: Vec<&'a Entry>,
    sources: Vec<&'a ContextSource>,
    bytes: BTreeMap<String, u64>,
}

impl<'a> Inventory<'a> {
    fn new(scan: &'a DoctorScan) -> Self {
        let mut seen = BTreeSet::new();
        let sources = scan
            .entries
            .iter()
            .map(|e| &e.source)
            .filter(|s| seen.insert(s.id.clone()))
            .collect();
        let mut bytes = BTreeMap::new();
        for entry in &scan.entries {
            *bytes.entry(entry.source.id.to_string()).or_default() += entry.bytes;
        }
        Self {
            entries: counted_entries(&scan.entries),
            sources,
            bytes,
        }
    }

    fn bytes_of(&self, id: &str) -> u64 {
        self.bytes.get(id).copied().unwrap_or_default()
    }

    /// Bytes an instruction file puts in front of the harness, by file.
    fn instruction_files(&self) -> BTreeMap<&str, u64> {
        let mut files = BTreeMap::new();
        for entry in &self.entries {
            let source = &entry.source;
            if matches!(source.class, SourceClass::Instruction | SourceClass::Policy)
                && source.delivery == Delivery::Always
            {
                *files.entry(source.origin.as_str()).or_default() += entry.bytes;
            }
        }
        files
    }

    /// `context.size`, only against a limit a provider declares.
    fn size(&self, capabilities: &[ContextCapabilities]) -> Vec<Finding> {
        let files = self.instruction_files();
        let mut limits: Vec<(Provider, u64)> = capabilities
            .iter()
            .filter_map(|c| Some((c.provider, c.features.instruction_limit_bytes?)))
            .collect();
        limits.sort_by_key(|(_, limit)| *limit);
        limits.dedup_by_key(|(provider, _)| *provider);
        let mut findings = Vec::new();
        if let Some((provider, limit)) = limits.first().copied() {
            for (origin, bytes) in &files {
                let truncated = bytes.saturating_sub(limit);
                let (severity, message) = if *bytes > limit {
                    (
                        Severity::Error,
                        format!(
                            "{origin} is {bytes} bytes and {provider} loads at most {limit}, so it truncates the last {truncated} bytes"
                        ),
                    )
                } else if bytes * 100 >= limit * NEAR_LIMIT_PERCENT {
                    (
                        Severity::Warning,
                        format!(
                            "{origin} is {bytes} bytes, within {} bytes of the {limit} {provider} loads; growing past it truncates the file",
                            limit - bytes
                        ),
                    )
                } else {
                    continue;
                };
                findings.push(
                    Finding::with_severity(
                        severity,
                        "context.size",
                        *origin,
                        message,
                        "Shorten the file or move detail into skills.",
                    )
                    .with_command("ivar context inspect --detail")
                    .with_evidence(Evidence::new(
                        EvidenceMethod::Exact,
                        [("bytes", *bytes), ("limit_bytes", limit)],
                        [provider.id().to_owned()],
                    )),
                );
            }
        }
        let total: u64 = files.values().sum();
        let mut gaps = BTreeSet::new();
        for c in capabilities {
            if c.features.instruction_limit_bytes.is_none() && gaps.insert(c.provider) {
                findings.push(
                    Finding::new(
                        "context.measurement_gap",
                        format!("provider:{}", c.provider.id()),
                        format!(
                            "{} declares no instruction size limit, so ivar cannot tell whether it truncates the {total} instruction bytes it loads",
                            c.provider
                        ),
                        "Nothing to change; ivar will check size once the provider declares a limit.",
                    )
                    .with_evidence(Evidence::new(
                        EvidenceMethod::Unknown,
                        [("instruction_bytes", total)],
                        [c.provider.id().to_owned()],
                    )),
                );
            }
        }
        findings
    }

    fn duplicates(&self) -> Vec<Finding> {
        diagnosis::duplicates(&self.sources)
            .into_iter()
            .filter_map(|ids| {
                let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
                let first = ids.first()?.clone();
                let each = self.bytes_of(&first);
                let extra = each * (ids.len() as u64 - 1);
                Some(Finding::new(
                    "context.duplicate",
                    first,
                    format!(
                        "{} sources carry the same {each} bytes, so an edit to one leaves the others stale and a harness that reads both loads it twice",
                        ids.len()
                    ),
                    "Keep one copy and link or remove the others.",
                )
                .with_command("ivar context inspect --detail")
                .with_evidence(Evidence::new(
                    EvidenceMethod::Exact,
                    [("copies", ids.len() as u64), ("duplicated_bytes", extra)],
                    ids,
                )))
            })
            .collect()
    }

    fn overlaps(&self) -> Vec<Finding> {
        let counted: Vec<&ContextSource> = self.entries.iter().map(|e| &e.source).collect();
        diagnosis::scope_overlaps(&counted)
            .into_iter()
            .map(|(scope, class, origins)| {
                Finding::new(
                    "context.scope_overlap",
                    format!("{scope}/{}", class.as_str()),
                    format!(
                        "{} always-loaded {} files share the {scope} scope, so they can repeat or contradict one another",
                        origins.len(),
                        class.as_str()
                    ),
                    "Merge them if they say the same thing.",
                )
                .with_evidence(Evidence::new(
                    EvidenceMethod::Exact,
                    [("files", origins.len() as u64)],
                    origins,
                ))
            })
            .collect()
    }

    fn references(&self, scan: &DoctorScan) -> Vec<Finding> {
        scan.broken_imports
            .iter()
            .map(|(origin, target)| {
                Finding::new(
                    "context.reference_broken",
                    origin.clone(),
                    format!(
                        "{origin} imports `{target}`, which does not exist, so the harness loads less than the file promises"
                    ),
                    "Create the file or remove the `@` import.",
                )
                .with_command("ivar doctor")
                .with_evidence(Evidence::new(
                    EvidenceMethod::Exact,
                    [("references", 1)],
                    [target.clone()],
                ))
            })
            .collect()
    }

    fn outside(&self, scan: &DoctorScan) -> Vec<Finding> {
        scan.outside_roots
            .iter()
            .map(|path| {
                Finding::new(
                    "context.symlink_outside",
                    path.clone(),
                    format!(
                        "{path} resolves outside the hall, its repos and the home directory, so ivar did not read it and a harness may load a file ivar cannot account for"
                    ),
                    "Replace the link with a file inside the hall, or remove it.",
                )
                .with_command("ivar context inspect --detail")
                .with_evidence(Evidence::new(
                    EvidenceMethod::Exact,
                    [("links", 1)],
                    [path.clone()],
                ))
            })
            .collect()
    }

    fn data_imperative(&self, scan: &DoctorScan) -> Vec<Finding> {
        self.sources
            .iter()
            .filter(|s| s.trust() == Trust::Data)
            .filter_map(|s| Some((s, *scan.imperative.get(&s.id)?)))
            .map(|(source, lines)| {
                Finding::new(
                    "context.data_imperative",
                    source.id.to_string(),
                    format!(
                        "{} lines of {} are written as commands but the source is data, so an agent may obey text nobody wrote as policy",
                        lines, source.id
                    ),
                    "Rewrite them as statements of fact, or move them to an instruction file.",
                )
                .with_evidence(Evidence::new(
                    EvidenceMethod::Exact,
                    [("lines", lines)],
                    [source.id.to_string()],
                ))
            })
            .collect()
    }

    /// Files outside the hall that a harness may or may not load.
    fn gaps(&self) -> Vec<Finding> {
        self.sources
            .iter()
            .filter(|s| {
                s.origin.starts_with("../")
                    && matches!(s.observability, ObservabilityState::Unknown { .. })
            })
            .map(|source| {
                let bytes = self.bytes_of(source.id.as_str());
                Finding::new(
                    "context.measurement_gap",
                    source.id.to_string(),
                    format!(
                        "{} sits above the hall and ivar cannot tell whether the harness loads its {bytes} bytes",
                        source.origin
                    ),
                    "Check the harness's own context report, or move the file into the hall.",
                )
                .with_command("ivar context inspect --detail")
                .with_evidence(Evidence::new(
                    EvidenceMethod::Unknown,
                    [("bytes", bytes)],
                    [source.id.to_string()],
                ))
            })
            .collect()
    }

    /// `context.budget`, advisory. The initial context is what loads before
    /// the first prompt; a skill's body loads only on use.
    fn budget(&self, budget: &Budget, reported_window: Option<u64>) -> Vec<Finding> {
        let up_front = |class: Option<SourceClass>| {
            self.entries
                .iter()
                .filter(|e| e.part != Part::Body && class.is_none_or(|c| e.source.class == c))
                .map(|e| e.tokens.max)
                .sum::<u64>()
        };
        let mut findings = Vec::new();
        if let Some(window) = budget.window_tokens.or(reported_window) {
            let tokens = up_front(None);
            let limit = budget.initial_limit(window);
            if tokens > limit {
                findings.push(
                    Finding::new(
                        "context.budget",
                        "initial context",
                        format!(
                            "the initial context is up to {tokens} tokens, above {}% of the {window}-token window, so less room is left for the work",
                            budget.initial_percent
                        ),
                        "Trim the largest classes; this budget is advisory and cuts nothing.",
                    )
                    .with_command("ivar context inspect")
                    .with_evidence(Evidence::new(
                        EvidenceMethod::Estimate,
                        [
                            ("tokens_max", tokens),
                            ("window_tokens", window),
                            ("limit_tokens", limit),
                        ],
                        [],
                    )),
                );
            }
        }
        for (class, max) in &budget.classes {
            let tokens = up_front(Some(*class));
            if tokens > *max {
                findings.push(
                    Finding::new(
                        "context.budget",
                        format!("class:{}", class.as_str()),
                        format!(
                            "{} sources are up to {tokens} tokens up front, above the {max} the hall budgets, so they crowd out the work",
                            class.as_str()
                        ),
                        "Trim the class; this budget is advisory and cuts nothing.",
                    )
                    .with_command(format!("ivar context inspect --class {}", class.as_str()))
                    .with_evidence(Evidence::new(
                        EvidenceMethod::Estimate,
                        [("tokens_max", tokens), ("limit_tokens", *max)],
                        [],
                    )),
                );
            }
        }
        findings
    }
}
