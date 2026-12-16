//! Cross-repo contracts: the pairs a hall declares in `ivar.contracts.json`
//! (a producer and a consumer repo that must keep agreeing), and what the
//! delivery preview shows of the ones a feature's diff triggers.
//!
//! Pure parsing and validation. Reading the file, the diff and the checkouts
//! is the action layer's work (`action/feature/deliver/contracts.rs`); this
//! module only says what a valid declaration is, and never echoes file
//! content in a refusal.

use serde::{Deserialize, Serialize};

use super::name::RepoName;
use crate::error::{Failure, FixAction};

/// The only file format version this build reads.
pub const VERSION: u64 = 1;

/// The refusal code for any invalid declaration.
pub const INVALID_CODE: &str = "deliver.contract_invalid";

/// One declared contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contract {
    /// Unique kebab-case id.
    pub id: String,
    /// The slug of `docs/memory/decision/<slug>.md`.
    pub decision: String,
    pub producer: ContractSide,
    pub consumer: ContractSide,
    /// A simple file name in `.ivar/scripts/`.
    pub script: String,
}

/// One side of a contract: a repo and the exact paths or directory prefixes
/// in it that the contract covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractSide {
    pub repo: RepoName,
    pub paths: Vec<String>,
}

impl ContractSide {
    /// Whether `changed` (repo-relative, `/`-separated) is equal to one of
    /// the paths or lies beneath one as a directory prefix.
    #[must_use]
    pub fn covers(&self, changed: &str) -> bool {
        self.paths.iter().any(|path| {
            changed == path
                || changed
                    .strip_prefix(path.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    version: u64,
    contracts: Vec<RawContract>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawContract {
    id: String,
    decision: String,
    producer: RawSide,
    consumer: RawSide,
    script: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSide {
    repo: String,
    paths: Vec<String>,
}

/// Parse and validate `ivar.contracts.json`'s text against the hall's repos.
///
/// Returns the contracts in ascending id order. An empty `contracts` list is
/// valid and returns an empty vector.
///
/// # Errors
///
/// `deliver.contract_invalid`, naming the contract and the reason, never the
/// file's content.
pub fn parse_contracts(text: &str, repos: &[RepoName]) -> Result<Vec<Contract>, Failure> {
    let raw: RawFile = serde_json::from_str(text).map_err(|error| {
        invalid(
            None,
            &format!(
                "the file is not a valid version {VERSION} contracts document (line {}, column {})",
                error.line(),
                error.column()
            ),
        )
    })?;
    if raw.version != VERSION {
        return Err(invalid(None, &format!("`version` must be {VERSION}")));
    }
    let mut contracts = Vec::with_capacity(raw.contracts.len());
    for entry in raw.contracts {
        contracts.push(validate(entry, repos)?);
    }
    contracts.sort_by(|a, b| a.id.cmp(&b.id));
    for pair in contracts.windows(2) {
        if let [first, second] = pair
            && first.id == second.id
        {
            return Err(invalid(
                Some(&first.id),
                "the id is declared more than once",
            ));
        }
    }
    Ok(contracts)
}

fn validate(raw: RawContract, repos: &[RepoName]) -> Result<Contract, Failure> {
    // The id is validated first so every later reason can cite it safely.
    if !is_kebab(&raw.id) {
        return Err(invalid(
            None,
            "a contract `id` must be lowercase kebab-case (letters, digits, single dashes)",
        ));
    }
    let id = raw.id.as_str();
    if !is_kebab(&raw.decision) {
        return Err(invalid(
            Some(id),
            "`decision` must be a kebab-case slug of docs/memory/decision/<slug>.md",
        ));
    }
    if !is_simple_name(&raw.script) {
        return Err(invalid(
            Some(id),
            "`script` must be a simple file name in .ivar/scripts/",
        ));
    }
    let producer = validate_side("producer", raw.producer, repos, id)?;
    let consumer = validate_side("consumer", raw.consumer, repos, id)?;
    if producer.repo == consumer.repo {
        return Err(invalid(
            Some(id),
            "`producer` and `consumer` must name different repos",
        ));
    }
    Ok(Contract {
        id: raw.id,
        decision: raw.decision,
        producer,
        consumer,
        script: raw.script,
    })
}

fn validate_side(
    role: &str,
    raw: RawSide,
    repos: &[RepoName],
    id: &str,
) -> Result<ContractSide, Failure> {
    let repo = RepoName::new(raw.repo)
        .ok()
        .filter(|name| repos.contains(name))
        .ok_or_else(|| {
            invalid(
                Some(id),
                &format!("`{role}.repo` is not a repo declared in ivar.json"),
            )
        })?;
    if raw.paths.is_empty() {
        return Err(invalid(
            Some(id),
            &format!("`{role}.paths` must not be empty"),
        ));
    }
    for path in &raw.paths {
        if let Some(reason) = path_problem(path) {
            return Err(invalid(Some(id), &format!("`{role}.paths` entry {reason}")));
        }
    }
    let mut paths = raw.paths;
    paths.sort();
    paths.dedup();
    Ok(ContractSide { repo, paths })
}

/// Why `path` is not an exact path or directory prefix, or `None` when it is.
fn path_problem(path: &str) -> Option<&'static str> {
    if path.is_empty() {
        return Some("is empty");
    }
    if path.starts_with('/') {
        return Some("is absolute");
    }
    if path.contains('\\') {
        return Some("contains a backslash");
    }
    if path.chars().any(|c| c.is_control()) {
        return Some("contains a control character");
    }
    if path
        .chars()
        .any(|c| matches!(c, '*' | '?' | '[' | ']' | '{' | '}'))
    {
        return Some("contains a glob character");
    }
    for segment in path.split('/') {
        match segment {
            "" => return Some("has an empty segment"),
            "." => return Some("has a `.` segment"),
            ".." => return Some("has a `..` segment"),
            _ => {}
        }
    }
    None
}

/// A file name that is one plain segment: no separator, no leading dot, no
/// control character.
fn is_simple_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains(['/', '\\'])
        && !name.chars().any(|c| c.is_control())
}

fn is_kebab(value: &str) -> bool {
    !value.is_empty()
        && value.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// The refusal for an invalid declaration. `contract` is only ever an id that
/// already passed validation, so the message carries no arbitrary file text.
#[must_use]
pub fn invalid(contract: Option<&str>, reason: &str) -> Failure {
    let subject = contract.map_or_else(
        || "ivar.contracts.json".to_owned(),
        |id| format!("contract `{id}`"),
    );
    Failure::blocked(INVALID_CODE, format!("{subject} is invalid: {reason}"))
        .expected("a valid ivar.contracts.json (version 1) or no such file")
        .actual(format!("{subject}: {reason}"))
        .fix(FixAction::safe(
            "deliver.fix_contracts",
            "Fix ivar.contracts.json in the hall (or remove the file), then preview again.",
        ))
}

/// Which checkout a participant's revision comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParticipantSource {
    /// The repo is promoted into the feature: its branch carries the work.
    Promoted,
    /// The repo was never promoted: its clean default checkout is context.
    Context,
}

/// One side of a triggered contract, as the preview shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContractParticipant {
    pub repo: RepoName,
    /// The declared paths, in sorted order.
    pub paths: Vec<String>,
    pub source: ParticipantSource,
    /// The commit read from `refs/heads/<branch>`, or `null` when it could
    /// not be read.
    #[serde(default)]
    pub sha: Option<String>,
    /// Whether the feature's diff touched this side's paths.
    pub changed: bool,
}

/// A contract the feature's diff triggered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryContract {
    pub id: String,
    pub decision: String,
    pub script: String,
    /// SHA-256 of the whole `ivar.contracts.json`.
    pub config_sha256: String,
    /// SHA-256 of the decision page, or `null` when it does not exist.
    #[serde(default)]
    pub decision_sha256: Option<String>,
    /// SHA-256 of the script, or `null` when it does not exist.
    #[serde(default)]
    pub script_sha256: Option<String>,
    pub producer: ContractParticipant,
    pub consumer: ContractParticipant,
    /// What delivery still has to do for this contract; never a blocker.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending: Vec<String>,
    /// Everything that refuses delivery for this contract.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blockers: Vec<String>,
}

#[cfg(test)]
#[path = "../../tests/unit/domain/contract.rs"]
mod tests;
