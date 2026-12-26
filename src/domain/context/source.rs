//! What a context source is: its class, identity and attributes.

use std::ops::Range;

use sha2::{Digest, Sha256};

use super::policy::{self, LineRange};

/// The seven classes of context. `policy` is never cut, deferred or budgeted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SourceClass {
    Policy,
    Instruction,
    Skill,
    ToolSchema,
    Memory,
    Injected,
    External,
}

impl SourceClass {
    pub const ALL: [Self; 7] = [
        Self::Policy,
        Self::Instruction,
        Self::Skill,
        Self::ToolSchema,
        Self::Memory,
        Self::Injected,
        Self::External,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Policy => "policy",
            Self::Instruction => "instruction",
            Self::Skill => "skill",
            Self::ToolSchema => "tool_schema",
            Self::Memory => "memory",
            Self::Injected => "injected",
            Self::External => "external",
        }
    }

    /// Whether anything of this class may be cut, deferred or budgeted away.
    /// The single answer every budget or trimming path must ask.
    #[must_use]
    pub const fn is_protected(self) -> bool {
        matches!(self, Self::Policy)
    }

    /// Only authored instruction files can hold policy. Retrieved content
    /// (memory, injected, external) never becomes policy, whatever markers it
    /// carries.
    #[must_use]
    pub const fn may_hold_policy(self) -> bool {
        matches!(self, Self::Policy | Self::Instruction)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scope {
    Hall,
    Repo(String),
    Feature(String),
    Agent(String),
    User,
}

impl std::fmt::Display for Scope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Hall => f.write_str("hall"),
            Self::Repo(n) => write!(f, "repo:{n}"),
            Self::Feature(n) => write!(f, "feature:{n}"),
            Self::Agent(n) => write!(f, "agent:{n}"),
            Self::User => f.write_str("user"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Owner {
    Ivar,
    Project,
    User,
    Vendor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Delivery {
    Always,
    PathScoped,
    OnDemand,
    Native,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Observability {
    Exact,
    Reported,
    Inferred,
}

/// Observability, or the stated reason there is none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObservabilityState {
    Known(Observability),
    Unknown { reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Trust {
    Authoritative,
    Data,
}

impl Trust {
    /// Derived from class and owner, never configured. First match wins.
    #[must_use]
    pub const fn derive(class: SourceClass, owner: Owner) -> Self {
        match (class, owner) {
            (SourceClass::Memory | SourceClass::Injected, _) => Self::Data,
            (SourceClass::External, Owner::User) => Self::Authoritative,
            (SourceClass::External, _) => Self::Data,
            _ => Self::Authoritative,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verified {
    Ok,
    Stale,
    Unknown,
    NotApplicable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Freshness {
    /// From git log, or the last time ivar saw the hash.
    pub changed_at: Option<String>,
    pub verified: Verified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageValue {
    Unknown,
    NotApplicable,
    Yes,
    No,
}

/// Usage is `unknown` until telemetry exists; instructions and policy never
/// have a per-session usage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Usage {
    pub loaded: UsageValue,
    pub used: UsageValue,
    pub last_used_at: Option<String>,
}

impl Usage {
    #[must_use]
    pub const fn for_class(class: SourceClass) -> Self {
        let value = match class {
            SourceClass::Policy | SourceClass::Instruction => UsageValue::NotApplicable,
            _ => UsageValue::Unknown,
        };
        Self {
            loaded: value,
            used: value,
            last_used_at: None,
        }
    }
}

/// `class:logical-path`, relative to the hall or repo, never a physical path.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SourceId(String);

impl SourceId {
    #[must_use]
    pub fn new(class: SourceClass, logical_path: &str) -> Self {
        Self(format!("{}:{logical_path}", class.as_str()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for SourceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The sha256 of `content`, hex-encoded: a source's version.
#[must_use]
pub fn content_hash(content: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(64);
    for byte in Sha256::digest(content) {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// A file, or a region of a file that ivar manages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextSource {
    pub id: SourceId,
    pub class: SourceClass,
    /// Logical path, relative to the hall or the repo.
    pub origin: String,
    /// Lines of the file this source covers; `None` for the whole file.
    pub region: Option<LineRange>,
    pub scope: Scope,
    pub owner: Owner,
    pub delivery: Delivery,
    pub observability: ObservabilityState,
    /// sha256 of the content, stored next to the id.
    pub version: String,
    /// Whether the instruction file contains only imports and blank lines.
    pub import_only: bool,
    /// The canonical source this generated artifact is a copy of.
    pub derived_from: Option<SourceId>,
    /// The source of another scope that is this same file on disk.
    pub same_file_as: Option<SourceId>,
    pub freshness: Freshness,
    pub usage: Usage,
}

impl ContextSource {
    #[must_use]
    pub fn new(
        class: SourceClass,
        origin: &str,
        scope: Scope,
        owner: Owner,
        delivery: Delivery,
        observability: ObservabilityState,
        content: &[u8],
    ) -> Self {
        Self {
            id: SourceId::new(class, origin),
            class,
            origin: origin.to_owned(),
            region: None,
            scope,
            owner,
            delivery,
            observability,
            version: content_hash(content),
            import_only: false,
            derived_from: None,
            same_file_as: None,
            freshness: Freshness {
                changed_at: None,
                verified: Verified::Unknown,
            },
            usage: Usage::for_class(class),
        }
    }

    #[must_use]
    pub fn derived_from(mut self, canonical: SourceId) -> Self {
        self.derived_from = Some(canonical);
        self
    }

    /// Whether this is a second copy of a canonical source, rather than that
    /// source's own file reached from another scope.
    #[must_use]
    pub fn is_copy(&self) -> bool {
        self.derived_from.is_some() && self.derived_from != self.same_file_as
    }

    #[must_use]
    pub const fn trust(&self) -> Trust {
        Trust::derive(self.class, self.owner)
    }
}

/// The sources to count: a derived copy whose canonical source is present is
/// not counted again, and a repeated id counts once.
#[must_use]
pub fn counted(sources: &[ContextSource]) -> Vec<&ContextSource> {
    let mut seen = std::collections::HashSet::new();
    sources
        .iter()
        .filter(|s| {
            let duplicate_of_present = s
                .derived_from
                .as_ref()
                .is_some_and(|canonical| sources.iter().any(|o| &o.id == canonical));
            !duplicate_of_present && seen.insert(s.id.clone())
        })
        .collect()
}

/// One classified region of `HALL.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HallRegion {
    pub class: SourceClass,
    pub owner: Owner,
    pub lines: LineRange,
    /// Whether the class comes from explicit markers. An unmarked `HALL.md`
    /// is `policy` for classification only.
    pub explicit: bool,
}

/// Classify `HALL.md` into regions.
///
/// - an explicit `ivar:policy` block is `policy`, owner `project`;
/// - the `ivar:managed` region is always `instruction`, owner `ivar`;
/// - with no explicit block, the rest of the file is `policy` (implicit);
///   with one, the rest is `instruction`, owner `project`;
/// - where markers overlap, policy wins.
#[must_use]
pub fn classify_hall(content: &str) -> Vec<HallRegion> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Label {
        ExplicitPolicy,
        Managed,
        Rest,
    }
    let layout = policy::scan(content);
    let mut cuts = vec![0, content.len()];
    for r in layout
        .policy
        .iter()
        .map(|b| &b.bytes)
        .chain(layout.managed.iter())
    {
        cuts.extend([r.start, r.end]);
    }
    cuts.sort_unstable();
    cuts.dedup();

    let inside = |r: &Range<usize>, at: usize| r.start <= at && at < r.end;
    let mut segments: Vec<(Range<usize>, Label)> = Vec::new();
    for pair in cuts.windows(2) {
        let [start, end] = *pair else { continue };
        let label = if layout.policy.iter().any(|b| inside(&b.bytes, start)) {
            Label::ExplicitPolicy
        } else if layout.managed.as_ref().is_some_and(|m| inside(m, start)) {
            Label::Managed
        } else {
            Label::Rest
        };
        match segments.last_mut() {
            Some((range, last)) if *last == label => range.end = end,
            _ => segments.push((start..end, label)),
        }
    }

    let has_explicit = !layout.policy.is_empty();
    segments
        .into_iter()
        .filter(|(range, label)| {
            *label != Label::Rest
                || content
                    .get(range.clone())
                    .is_some_and(|t| !t.trim().is_empty())
        })
        .map(|(range, label)| {
            let (class, owner, explicit) = match label {
                Label::ExplicitPolicy => (SourceClass::Policy, Owner::Project, true),
                Label::Managed => (SourceClass::Instruction, Owner::Ivar, true),
                Label::Rest if has_explicit => (SourceClass::Instruction, Owner::Project, false),
                Label::Rest => (SourceClass::Policy, Owner::Project, false),
            };
            let lines = LineRange {
                start: policy::line_of(content, range.start),
                end: policy::line_of(content, range.end.saturating_sub(1).max(range.start)),
            };
            HallRegion {
                class,
                owner,
                lines,
                explicit,
            }
        })
        .collect()
}

/// The only sources a budget, deferral or trimming step may touch. Every such
/// path must start from this list, so `policy` is never in reach.
#[must_use]
pub fn cuttable(sources: &[ContextSource]) -> Vec<&ContextSource> {
    sources.iter().filter(|s| !s.class.is_protected()).collect()
}
