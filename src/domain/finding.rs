//! The one finding type the diagnostic commands share.
//!
//! `ivar doctor`, `ivar skill doctor`, `ivar memory lint` and `ivar plan lint`
//! each used to carry their own problem shape. They now report [`Finding`]s,
//! so a consumer reads one schema and a later check adds a code, not a type.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// How much a finding matters. Only the exit code depends on it: the JSON
/// keeps every finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Something is broken. `ivar doctor` exits 1.
    Error,
    /// Advisory: nothing is broken yet. Exits 1 only under `--strict`.
    Warning,
    /// For information. Never changes the exit code.
    Info,
}

impl Severity {
    /// The word printed before a finding and stored in JSON.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
        }
    }
}

/// How sure the agent that raised a semantic finding is. Only the semantic
/// codes carry one: a deterministic finding is proved, not believed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    Low,
    Medium,
    High,
}

impl Confidence {
    /// The word printed beside a semantic finding and stored in JSON.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

/// How the numbers in an [`Evidence`] were obtained.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EvidenceMethod {
    /// Counted or read, not derived.
    Exact,
    /// Derived; the true value may differ.
    Estimate,
    /// Not measurable here. The numbers say nothing.
    Unknown,
}

/// What a finding rests on: numbers and ids only, never file content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Evidence {
    /// Whether the numbers are exact, estimated or unknown.
    pub method: EvidenceMethod,
    /// Named counts, e.g. `bytes`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub numbers: BTreeMap<String, u64>,
    /// Ids of the things measured.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ids: Vec<String>,
}

impl Evidence {
    /// Evidence of `method` from named counts and the ids they were measured on.
    #[must_use]
    pub fn new<'a>(
        method: EvidenceMethod,
        numbers: impl IntoIterator<Item = (&'a str, u64)>,
        ids: impl IntoIterator<Item = String>,
    ) -> Self {
        Self {
            method,
            numbers: numbers
                .into_iter()
                .map(|(name, n)| (name.to_owned(), n))
                .collect(),
            ids: ids.into_iter().collect(),
        }
    }
}

/// What to do about a finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Fix {
    /// The action to take.
    pub action: String,
    /// The command that carries it out or verifies it, when there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

/// One problem a diagnostic found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// A stable code for the problem, e.g. `repo.bare_missing`.
    pub code: &'static str,
    /// How much it matters.
    pub severity: Severity,
    /// What it is about: a source id, a path or a name.
    pub subject: String,
    /// The human text of the finding.
    ///
    /// An existing finding keeps its text exactly, even when it does not read
    /// as problem and impact; nobody rewrites one. A finding added later (the
    /// `context.*` codes) states the problem and its impact in one sentence.
    pub message: String,
    /// Numbers and ids behind the finding. `None` for every check that
    /// predates evidence.
    pub evidence: Option<Evidence>,
    /// The action to take. Left out of the JSON when there is none.
    #[serde(skip_serializing_if = "Fix::is_empty")]
    pub fix: Fix,
    /// Whether the user may silence it.
    pub suppressible: bool,
    /// How sure the agent behind a semantic finding is. Absent for every
    /// other finding, and then left out of the JSON.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<Confidence>,
}

impl Fix {
    /// Whether there is neither an action nor a command.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.action.is_empty() && self.command.is_none()
    }
}

impl Finding {
    /// A finding with the severity the table gives `code`, no evidence, and
    /// not suppressible.
    #[must_use]
    pub fn new(
        code: &'static str,
        subject: impl Into<String>,
        message: impl Into<String>,
        fix: impl Into<String>,
    ) -> Self {
        Self::with_severity(severity_of(code), code, subject, message, fix)
    }

    /// A finding with an explicit severity, for checks that keep their own.
    #[must_use]
    pub fn with_severity(
        severity: Severity,
        code: &'static str,
        subject: impl Into<String>,
        message: impl Into<String>,
        fix: impl Into<String>,
    ) -> Self {
        Self {
            code,
            severity,
            subject: subject.into(),
            message: message.into(),
            evidence: None,
            fix: Fix {
                action: fix.into(),
                command: None,
            },
            suppressible: false,
            confidence: None,
        }
    }

    /// A short hash of the evidence, so two runs tell a finding whose numbers
    /// moved from one that did not. Findings without evidence share one value.
    #[must_use]
    pub fn evidence_hash(&self) -> String {
        let text = self.evidence.as_ref().map_or_else(String::new, |e| {
            format!("{:?}|{:?}|{:?}", e.method, e.numbers, e.ids)
        });
        crate::domain::context::content_hash(text.as_bytes())
            .chars()
            .take(12)
            .collect()
    }

    /// The same finding with its evidence.
    #[must_use]
    pub fn with_evidence(mut self, evidence: Evidence) -> Self {
        self.evidence = Some(evidence);
        self
    }

    /// The same finding, marked as one the user may silence.
    #[must_use]
    pub const fn suppressible(mut self) -> Self {
        self.suppressible = true;
        self
    }

    /// The same finding with the confidence of the agent that raised it.
    #[must_use]
    pub const fn with_confidence(mut self, confidence: Confidence) -> Self {
        self.confidence = Some(confidence);
        self
    }

    /// Whether the finding is a hypothesis of an agent, not a proven fact.
    #[must_use]
    pub const fn is_hypothesis(&self) -> bool {
        self.confidence.is_some()
    }

    /// The same finding with the command that carries out or verifies its fix.
    #[must_use]
    pub fn with_command(mut self, command: impl Into<String>) -> Self {
        self.fix.command = Some(command.into());
        self
    }
}

/// How many findings of each severity.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub error: usize,
    pub warning: usize,
    pub info: usize,
}

impl Summary {
    /// Count `findings` by severity.
    #[must_use]
    pub fn of(findings: &[Finding]) -> Self {
        let mut summary = Self::default();
        for finding in findings {
            match finding.severity {
                Severity::Error => summary.error += 1,
                Severity::Warning => summary.warning += 1,
                Severity::Info => summary.info += 1,
            }
        }
        summary
    }

    /// The exit code: 1 for any error, or for any warning when `strict`.
    #[must_use]
    pub const fn exit_code(self, strict: bool) -> u8 {
        if self.error > 0 || (strict && self.warning > 0) {
            1
        } else {
            0
        }
    }
}

/// Codes that are not errors. Every other code `ivar doctor` emits is an
/// error, so a new code fails closed until it is listed here.
const NON_ERROR_CODES: &[(&str, Severity)] = &[
    ("skill.duplicate_name", Severity::Warning),
    ("skill.global.changed", Severity::Warning),
    ("skill.global.unreadable", Severity::Warning),
    ("skill.global.unpinned", Severity::Warning),
    ("skill.global.not_downloaded", Severity::Warning),
    ("skill.global.name_taken", Severity::Warning),
    ("skill.global.instructions_taken", Severity::Warning),
    ("skill.global.instructions_profile", Severity::Warning),
    ("skill.global.instructions_hidden", Severity::Warning),
    ("skill.global.link_stale", Severity::Warning),
    ("skill.global.nested_repository", Severity::Warning),
    ("skill.global.repository_busy", Severity::Warning),
    // Agents on a platform that cannot run them, and Docker running as root:
    // the hall is fine, and the first has no fix short of another machine.
    ("agent.unsupported_platform", Severity::Warning),
    ("agent.docker_rootful", Severity::Warning),
    // Legacy layouts and names.
    ("hall.working_docs_legacy_location", Severity::Warning),
    ("memory.legacy_docs", Severity::Warning),
    ("memory.legacy_hall_index", Severity::Warning),
    ("mcp.legacy_name", Severity::Warning),
    ("provider.legacy_command_modified", Severity::Warning),
    // Stale: a sync or a later run fixes it.
    ("provider.skill_stale", Severity::Warning),
    ("provider.command_stale", Severity::Warning),
    ("mcp.provider_config_stale", Severity::Warning),
    ("instructions.managed_block_stale", Severity::Warning),
    ("instructions.alias_generated_stale", Severity::Warning),
    // Instruction filtering needs a policy block to tell policy from the rest.
    ("instructions.filtering_unavailable", Severity::Info),
    ("integrate.staging_stale", Severity::Warning),
    ("repo.undeclared_clone", Severity::Warning),
    ("graph.repo_stale", Severity::Warning),
    ("graph.repo_incomplete", Severity::Warning),
    ("graph.watch_catchup_pending", Severity::Warning),
    // A repo skill that shares a name with a hall/user skill is already
    // resolved: it is available as `<repo>--<name>`, so nothing is broken.
    ("skill.repo_prefixed", Severity::Info),
    // A hand-made hall-root link into the skill dirs: diagnostic only, the
    // link is the user's.
    ("skill.root_link_unmanaged", Severity::Warning),
    ("skill.root_link_missing", Severity::Warning),
    // A copy an older ivar made at the hall root, which may hold an edit.
    ("skill.root_copy_outdated", Severity::Warning),
    // User edits ivar will not overwrite.
    ("provider.skill_modified", Severity::Warning),
    ("provider.command_modified", Severity::Warning),
    // Pending work.
    ("hall.sync_unpushed", Severity::Warning),
    ("hall.sync_in_progress", Severity::Warning),
    ("memory.page_uncommitted", Severity::Warning),
    ("memory.retention_overdue", Severity::Warning),
    ("memory.db_not_checked", Severity::Info),
    // An opt-in gateway that is absent or has another schema: reported, never fatal.
    ("context.gateway_missing", Severity::Info),
    // Kept from before the table: Codex trust that could not be checked.
    ("codex.trust_unverified", Severity::Warning),
    // A Codex home whose guard hook is untrusted: ivar's launches refuse it
    // anyway, so it only bites Codex started elsewhere.
    ("codex.guard_untrusted", Severity::Warning),
    // Context findings: advisory, except what is broken or truncated.
    ("context.duplicate", Severity::Warning),
    ("context.near_duplicate", Severity::Info),
    ("context.scope_overlap", Severity::Info),
    ("context.data_imperative", Severity::Warning),
    ("context.budget", Severity::Warning),
    ("context.measurement_gap", Severity::Info),
    ("context.pricing_stale", Severity::Info),
    ("context.generated_drift", Severity::Warning),
    ("context.suppression_unused", Severity::Warning),
    ("context.unused", Severity::Info),
    ("context.skill_format", Severity::Info),
    ("context.skill_directory", Severity::Info),
    ("context.skill_collision", Severity::Info),
    ("context.skill_budget", Severity::Info),
    // Semantic findings: hypotheses of the user's agent, never above a warning.
    ("context.conflict", Severity::Warning),
    ("context.scope_too_broad", Severity::Warning),
    ("context.stale_semantic", Severity::Warning),
    ("context.skill_generic", Severity::Warning),
    ("context.skill_ambiguous", Severity::Warning),
    ("context.skill_hidden_task", Severity::Warning),
    ("context.skill_description", Severity::Warning),
    ("context.skill_overlap", Severity::Warning),
];

/// The severity of `code`: [`NON_ERROR_CODES`] says, and anything else is an
/// error.
#[must_use]
pub fn severity_of(code: &str) -> Severity {
    NON_ERROR_CODES
        .iter()
        .find(|(known, _)| *known == code)
        .map_or(Severity::Error, |(_, severity)| *severity)
}

/// Every code with a non-error severity, for the table test.
#[must_use]
pub const fn non_error_codes() -> &'static [(&'static str, Severity)] {
    NON_ERROR_CODES
}

#[cfg(test)]
#[path = "../../tests/unit/domain/finding.rs"]
mod tests;
