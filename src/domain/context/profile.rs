//! Context profiles: which skills, sources and tools a session may see, and
//! how the layers that declare them resolve into one deterministic choice.
//!
//! Pure. Reading `ivar.json` and `.ivar/local.json` is the store's job, and
//! checking names against the hall on disk is the action's; this module owns
//! the rules ([ADR 0017](../../../docs/adr/0017-profile-precedence-and-the-local-overlay.md)):
//!
//! - Layers apply in the order hall, then local. The explicit `--profile`
//!   picks which profile resolves; it never defines one.
//! - A layer only restricts or adds. A local definition of a hall profile may
//!   narrow it and never widen it, and a profile that `extends` another may
//!   narrow it for the same reason.
//! - `extends` goes one level deep.
//! - `policy` is never dropped: [`Resolved::admits_source`] answers yes for a
//!   protected class whatever the lists say, and a list that names the class,
//!   or the id of a source that is all policy, is refused.
//! - The implicit `all` profile restricts nothing and is the default.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::source::{SourceClass, content_hash};
use super::tool_filter;

/// The name of the implicit profile. It restricts nothing and cannot be
/// defined, so a hall that declares no profile behaves as it always did.
pub const IMPLICIT: &str = "all";

/// The named groups of ivar's own MCP tools a profile may cite in
/// `ivar_tools`.
pub const IVAR_TOOL_GROUPS: [&str; 3] = ["context", "graph", "memory"];

/// The longest a profile name may be.
const MAX_NAME: usize = 32;

/// The prefix that makes a `sources` entry name a whole class.
const CLASS_PREFIX: &str = "class:";

/// A list of names to keep or to remove. Exactly one side is ever written: a
/// definition with both `allow` and `deny` does not parse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Selection {
    /// Only these.
    Allow(Vec<String>),
    /// Everything but these.
    Deny(Vec<String>),
}

impl Selection {
    /// The names this selection lists, whichever side.
    #[must_use]
    pub fn names(&self) -> &[String] {
        match self {
            Self::Allow(names) | Self::Deny(names) => names,
        }
    }

    /// Whether `name` passes the selection.
    #[must_use]
    pub fn admits(&self, name: &str) -> bool {
        match self {
            Self::Allow(names) => names.iter().any(|n| n == name),
            Self::Deny(names) => !names.iter().any(|n| n == name),
        }
    }

    fn normalised(self) -> Self {
        fn tidy(names: Vec<String>) -> Vec<String> {
            names
                .into_iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        }
        match self {
            Self::Allow(names) => Self::Allow(tidy(names)),
            Self::Deny(names) => Self::Deny(tidy(names)),
        }
    }

    /// `over` applied on top of `self`, when `over` only restricts.
    fn narrowed_by(&self, over: &Self) -> Option<Self> {
        let has = |names: &[String], n: &String| names.contains(n);
        let merged = match (self, over) {
            (Self::Allow(base), Self::Allow(l)) => l
                .iter()
                .all(|n| has(base, n))
                .then(|| Self::Allow(l.clone())),
            (Self::Deny(base), Self::Deny(l)) => {
                Some(Self::Deny(base.iter().chain(l).cloned().collect()))
            }
            (Self::Allow(base), Self::Deny(l)) => Some(Self::Allow(
                base.iter().filter(|n| !has(l, n)).cloned().collect(),
            )),
            (Self::Deny(base), Self::Allow(l)) => l
                .iter()
                .all(|n| !has(base, n))
                .then(|| Self::Allow(l.clone())),
        };
        merged.map(Self::normalised)
    }
}

/// One profile as a layer writes it. Every field is optional: an absent field
/// restricts nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileDef {
    /// Another profile of the hall to start from, one level deep.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extends: Option<String>,
    /// Which skills the session sees, by skill id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills: Option<Selection>,
    /// Which sources the session loads: a source id, or `class:<class>`.
    /// `policy` is always kept, and a list that names it is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources: Option<Selection>,
    /// Per hall MCP server, which of its tools the session sees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp: Option<BTreeMap<String, Selection>>,
    /// The groups of ivar's own MCP tools the session sees: `context`,
    /// `graph`, `memory`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ivar_tools: Option<Vec<String>>,
    /// Instruction sources the session loads on demand instead of up front,
    /// each by the user's recorded decision. Layers add to this list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_demand: Option<Vec<Deferral>>,
}

/// The user's decision to move one `instruction` source out of the initial
/// context. Its place gets a stub, and `context_inspect` opens it by id.
///
/// Only a person makes this decision, and it is recorded with who, when and
/// why. `policy` can never be deferred, and nothing here defers on its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Deferral {
    /// The source id, `instruction:<logical-path>`, as `ivar context inspect`
    /// prints it.
    pub source: String,
    /// The sha256 of the source content when it was decided, or a prefix of at
    /// least [`MIN_VERSION`] hex digits. A source whose content changed since
    /// is loaded again: the decision was about other text.
    pub version: String,
    /// Who decided.
    pub decided_by: String,
    /// When, as an RFC 3339 timestamp or a `YYYY-MM-DD` date.
    pub decided_at: String,
    /// Why, in one line.
    pub reason: String,
}

/// The fewest hex digits of a content hash a [`Deferral`] may cite.
pub const MIN_VERSION: usize = 12;

impl Deferral {
    /// Whether the decision was about exactly this content.
    #[must_use]
    pub fn covers(&self, content: &[u8]) -> bool {
        let hash = content_hash(content);
        self.version.len() >= MIN_VERSION && hash.starts_with(&self.version.to_ascii_lowercase())
    }
}

/// The profiles one layer declares, and the one it makes the default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layer {
    pub profiles: BTreeMap<String, ProfileDef>,
    pub default: Option<String>,
}

/// Every layer, lowest precedence first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layers {
    pub hall: Layer,
    pub local: Layer,
}

impl Layers {
    /// Every profile either layer defines, sorted. The implicit `all` is never
    /// among them: it cannot be defined.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.hall
            .profiles
            .keys()
            .chain(self.local.profiles.keys())
            .filter(|name| *name != IMPLICIT)
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
}

/// Which layer a setting came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerKind {
    Hall,
    Local,
}

impl fmt::Display for LayerKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Hall => "hall",
            Self::Local => "local",
        })
    }
}

/// Where a setting was written: a layer and the profile it sits in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Origin {
    pub layer: LayerKind,
    pub profile: String,
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.layer, self.profile)
    }
}

/// A resolved value and where it came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Tracked<T> {
    pub value: T,
    pub origin: Origin,
}

/// What chose the profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    /// `--profile`.
    Explicit,
    /// `default_profile` of `.ivar/local.json`.
    Local,
    /// `context.default_profile` of `ivar.json`.
    Hall,
    /// Nothing did: the implicit `all`.
    Implicit,
}

/// A reason a profile cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub code: &'static str,
    /// The profile, or `profile.setting`, it is about.
    pub subject: String,
    pub message: String,
}

impl Problem {
    fn new(code: &'static str, subject: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code,
            subject: subject.into(),
            message: message.into(),
        }
    }
}

/// The effective profile of a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Resolved {
    pub name: String,
    pub chosen_by: Choice,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skills: Option<Tracked<Selection>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sources: Option<Tracked<Selection>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub mcp: BTreeMap<String, Tracked<Selection>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ivar_tools: Option<Tracked<Vec<String>>>,
    /// The sources this profile defers, by recorded decision, in id order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub on_demand: Vec<Tracked<Deferral>>,
    /// A digest of the name and every setting, never of an origin: two halls
    /// that resolve to the same choice hash alike.
    pub hash: String,
}

/// A setting as `ivar context profile` prints it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SettingView {
    pub key: String,
    pub value: Value,
    pub origin: String,
}

impl Resolved {
    /// The implicit profile: nothing restricted.
    #[must_use]
    pub fn implicit(chosen_by: Choice) -> Self {
        Self::build(
            IMPLICIT.to_owned(),
            chosen_by,
            None,
            None,
            BTreeMap::new(),
            None,
            Vec::new(),
        )
    }

    fn build(
        name: String,
        chosen_by: Choice,
        skills: Option<Tracked<Selection>>,
        sources: Option<Tracked<Selection>>,
        mcp: BTreeMap<String, Tracked<Selection>>,
        ivar_tools: Option<Tracked<Vec<String>>>,
        mut on_demand: Vec<Tracked<Deferral>>,
    ) -> Self {
        on_demand.sort_by(|a, b| a.value.source.cmp(&b.value.source));
        let mut resolved = Self {
            name,
            chosen_by,
            skills,
            sources,
            mcp,
            ivar_tools,
            on_demand,
            hash: String::new(),
        };
        resolved.hash = resolved.digest();
        resolved
    }

    /// The hash of the implicit profile is the one snapshots had before
    /// profiles existed, so a hall that declares none keeps its history.
    fn digest(&self) -> String {
        if self.is_unrestricted() && self.name == IMPLICIT {
            return content_hash(IMPLICIT.as_bytes());
        }
        let value = json!({
            "name": self.name,
            "skills": self.skills.as_ref().map(|t| &t.value),
            "sources": self.sources.as_ref().map(|t| &t.value),
            "mcp": self.mcp.iter().map(|(k, t)| (k, &t.value)).collect::<BTreeMap<_, _>>(),
            "ivar_tools": self.ivar_tools.as_ref().map(|t| &t.value),
        });
        let mut value = value;
        if !self.on_demand.is_empty()
            && let Some(object) = value.as_object_mut()
        {
            object.insert(
                "on_demand".to_owned(),
                json!(self.on_demand.iter().map(|t| &t.value).collect::<Vec<_>>()),
            );
        }
        content_hash(value.to_string().as_bytes())
    }

    /// What a subagent running `agent` inside a session running `session` may
    /// see: what both admit. An agent only narrows its session, never widens
    /// it ([ADR 0017](../../../docs/adr/0017-profile-precedence-and-the-local-overlay.md)).
    ///
    /// The result carries the agent's name. Each setting is the intersection
    /// of the two: a setting only one side restricts is that side's, and a
    /// server only one side lists keeps that side's selection. Deferrals only
    /// take content out, so both sides' are kept, the session's first.
    #[must_use]
    pub fn intersect(agent: &Self, session: &Self) -> Self {
        fn both(
            a: Option<&Tracked<Selection>>,
            b: Option<&Tracked<Selection>>,
        ) -> Option<Tracked<Selection>> {
            match (a, b) {
                (Some(a), Some(b)) => Some(Tracked {
                    value: tool_filter::narrow(&a.value, &b.value),
                    origin: a.origin.clone(),
                }),
                (Some(only), None) | (None, Some(only)) => Some(only.clone()),
                (None, None) => None,
            }
        }
        let mut mcp = BTreeMap::new();
        for server in agent.mcp.keys().chain(session.mcp.keys()) {
            if let Some(both) = both(agent.mcp.get(server), session.mcp.get(server)) {
                mcp.insert(server.clone(), both);
            }
        }
        let ivar_tools = match (&agent.ivar_tools, &session.ivar_tools) {
            (Some(a), Some(b)) => Some(Tracked {
                value: a
                    .value
                    .iter()
                    .filter(|g| b.value.contains(g))
                    .cloned()
                    .collect(),
                origin: a.origin.clone(),
            }),
            (Some(only), None) | (None, Some(only)) => Some(only.clone()),
            (None, None) => None,
        };
        let mut on_demand = session.on_demand.clone();
        for d in &agent.on_demand {
            if !on_demand.iter().any(|t| t.value.source == d.value.source) {
                on_demand.push(d.clone());
            }
        }
        Self::build(
            agent.name.clone(),
            Choice::Explicit,
            both(agent.skills.as_ref(), session.skills.as_ref()),
            both(agent.sources.as_ref(), session.sources.as_ref()),
            mcp,
            ivar_tools,
            on_demand,
        )
    }

    /// The name a session record keeps: `None` for the implicit `all`.
    #[must_use]
    pub fn recorded_name(&self) -> Option<String> {
        (self.name != IMPLICIT).then(|| self.name.clone())
    }

    /// Whether the profile restricts nothing.
    #[must_use]
    pub fn is_unrestricted(&self) -> bool {
        self.skills.is_none()
            && self.sources.is_none()
            && self.mcp.is_empty()
            && self.ivar_tools.is_none()
            && self.on_demand.is_empty()
    }

    /// Whether a source is loaded under this profile. A protected class is
    /// always loaded.
    #[must_use]
    pub fn admits_source(&self, id: &str, class: SourceClass) -> bool {
        if class.is_protected() {
            return true;
        }
        let Some(sources) = &self.sources else {
            return true;
        };
        let by_class = format!("{CLASS_PREFIX}{}", class.as_str());
        match &sources.value {
            Selection::Allow(names) => names.iter().any(|n| n == id || *n == by_class),
            Selection::Deny(names) => !names.iter().any(|n| n == id || *n == by_class),
        }
    }

    /// Every setting with its value and origin, in a fixed order.
    #[must_use]
    pub fn settings(&self) -> Vec<SettingView> {
        let view = |key: String, value: Value, origin: &Origin| SettingView {
            key,
            value,
            origin: origin.to_string(),
        };
        let mut out = Vec::new();
        if let Some(t) = &self.skills {
            out.push(view("skills".into(), json!(t.value), &t.origin));
        }
        if let Some(t) = &self.sources {
            out.push(view("sources".into(), json!(t.value), &t.origin));
        }
        for (server, t) in &self.mcp {
            out.push(view(format!("mcp.{server}"), json!(t.value), &t.origin));
        }
        if let Some(t) = &self.ivar_tools {
            out.push(view("ivar_tools".into(), json!(t.value), &t.origin));
        }
        for t in &self.on_demand {
            out.push(view(
                format!("on_demand.{}", t.value.source),
                json!(t.value),
                &t.origin,
            ));
        }
        out
    }
}

/// Whether `name` is a profile name: lowercase, starting with a letter, then
/// letters, digits, `-` or `_`, at most 32 characters.
#[must_use]
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && name.len() <= MAX_NAME
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// A definition during the merge: each field knows its origin.
#[derive(Debug, Clone, Default)]
struct Merged {
    extends: Option<Tracked<String>>,
    skills: Option<Tracked<Selection>>,
    sources: Option<Tracked<Selection>>,
    mcp: BTreeMap<String, Tracked<Selection>>,
    ivar_tools: Option<Tracked<Vec<String>>>,
    on_demand: Vec<Tracked<Deferral>>,
}

fn tracked<T>(value: T, layer: LayerKind, profile: &str) -> Tracked<T> {
    Tracked {
        value,
        origin: Origin {
            layer,
            profile: profile.to_owned(),
        },
    }
}

fn from_def(def: &ProfileDef, layer: LayerKind, name: &str) -> Merged {
    Merged {
        extends: def.extends.clone().map(|e| tracked(e, layer, name)),
        skills: def
            .skills
            .clone()
            .map(|s| tracked(s.normalised(), layer, name)),
        sources: def
            .sources
            .clone()
            .map(|s| tracked(s.normalised(), layer, name)),
        mcp: def
            .mcp
            .iter()
            .flatten()
            .map(|(server, s)| (server.clone(), tracked(s.clone().normalised(), layer, name)))
            .collect(),
        ivar_tools: def.ivar_tools.clone().map(|g| {
            let groups: BTreeSet<String> = g.into_iter().collect();
            tracked(groups.into_iter().collect(), layer, name)
        }),
        on_demand: def
            .on_demand
            .iter()
            .flatten()
            .map(|d| tracked(d.clone(), layer, name))
            .collect(),
    }
}

/// `over` on top of `base`, field by field, refusing to widen.
fn narrow(
    base: Merged,
    over: &Merged,
    subject: &str,
    why: &str,
    problems: &mut Vec<Problem>,
) -> Merged {
    let mut out = base;
    let mut widen = |setting: &str| {
        problems.push(Problem::new(
            "profile.widens",
            format!("{subject}.{setting}"),
            format!("{why} may narrow `{setting}`, not widen it"),
        ));
    };
    if let Some(extends) = &over.extends {
        match &out.extends {
            Some(base) if base.value != extends.value => widen("extends"),
            _ => out.extends = Some(extends.clone()),
        }
    }
    narrow_selection(&mut out.skills, over.skills.as_ref(), "skills", &mut widen);
    narrow_selection(
        &mut out.sources,
        over.sources.as_ref(),
        "sources",
        &mut widen,
    );
    for (server, l) in &over.mcp {
        let mut slot = out.mcp.remove(server);
        narrow_selection(&mut slot, Some(l), &format!("mcp.{server}"), &mut widen);
        out.mcp.extend(slot.map(|t| (server.clone(), t)));
    }
    if let Some(l) = &over.ivar_tools {
        match &out.ivar_tools {
            Some(base) if !l.value.iter().all(|g| base.value.contains(g)) => widen("ivar_tools"),
            _ => out.ivar_tools = Some(l.clone()),
        }
    }
    // A deferral only takes content out, so a layer adds its own. The first
    // decision about a source stands.
    for d in &over.on_demand {
        if !out
            .on_demand
            .iter()
            .any(|t| t.value.source == d.value.source)
        {
            out.on_demand.push(d.clone());
        }
    }
    out
}

fn narrow_selection(
    slot: &mut Option<Tracked<Selection>>,
    over: Option<&Tracked<Selection>>,
    setting: &str,
    widen: &mut impl FnMut(&str),
) {
    let Some(over) = over else { return };
    match slot {
        None => *slot = Some(over.clone()),
        Some(base) => match base.value.narrowed_by(&over.value) {
            Some(value) => {
                *slot = Some(Tracked {
                    value,
                    origin: over.origin.clone(),
                });
            }
            None => widen(setting),
        },
    }
}

/// Resolve the effective profile.
///
/// `explicit` is the `--profile` choice. Every definition is checked, not
/// only the chosen one, so a broken layer fails the same way for everyone.
///
/// # Errors
///
/// Every [`Problem`] found: a malformed or reserved name, an unknown profile,
/// an `extends` that is unknown, deeper than one level or circular, a local
/// definition that widens, an unknown ivar tool group, or a list that names
/// `policy`.
pub fn resolve(layers: &Layers, explicit: Option<&str>) -> Result<Resolved, Vec<Problem>> {
    let mut problems = Vec::new();
    let mut check_names = |layer: &Layer, label: &str| {
        for name in layer.profiles.keys() {
            if name == IMPLICIT {
                problems.push(Problem::new(
                    "profile.reserved",
                    name,
                    format!(
                        "`{IMPLICIT}` is the implicit profile and cannot be defined in the {label} layer"
                    ),
                ));
            } else if !valid_name(name) {
                problems.push(invalid_name(name));
            }
        }
        for name in layer.default.iter().filter(|n| !valid_name(n)) {
            problems.push(invalid_name(name));
        }
    };
    check_names(&layers.hall, "hall");
    check_names(&layers.local, "local");

    let mut merged: BTreeMap<String, Merged> = layers
        .hall
        .profiles
        .iter()
        .map(|(n, d)| (n.clone(), from_def(d, LayerKind::Hall, n)))
        .collect();
    for (name, def) in &layers.local.profiles {
        let local = from_def(def, LayerKind::Local, name);
        let next = match merged.remove(name) {
            Some(hall) => narrow(hall, &local, name, "a local layer", &mut problems),
            None => local,
        };
        merged.insert(name.clone(), next);
    }

    let effective: BTreeMap<String, Merged> = merged
        .iter()
        .map(|(name, def)| {
            (
                name.clone(),
                apply_extends(name, def, &merged, &mut problems),
            )
        })
        .collect();
    for (name, def) in &effective {
        check_static(name, def, &mut problems);
    }

    let (chosen, chosen_by) = match (
        explicit,
        layers.local.default.as_deref(),
        layers.hall.default.as_deref(),
    ) {
        (Some(name), _, _) => (name, Choice::Explicit),
        (None, Some(name), _) => (name, Choice::Local),
        (None, None, Some(name)) => (name, Choice::Hall),
        (None, None, None) => (IMPLICIT, Choice::Implicit),
    };
    if explicit.is_some_and(|n| !valid_name(n)) {
        problems.push(invalid_name(chosen));
    }
    let picked = if chosen == IMPLICIT {
        None
    } else if let Some(def) = effective.get(chosen) {
        Some(def.clone())
    } else {
        if valid_name(chosen) {
            let known: Vec<&str> = effective.keys().map(String::as_str).collect();
            problems.push(Problem::new(
                "profile.unknown",
                chosen,
                format!(
                    "no profile named `{chosen}`; defined: {}",
                    if known.is_empty() {
                        IMPLICIT.to_owned()
                    } else {
                        format!("{IMPLICIT}, {}", known.join(", "))
                    }
                ),
            ));
        }
        None
    };

    if !problems.is_empty() {
        problems.sort_by(|a, b| (a.code, &a.subject).cmp(&(b.code, &b.subject)));
        problems.dedup();
        return Err(problems);
    }
    Ok(match picked {
        None => Resolved::implicit(chosen_by),
        Some(def) => Resolved::build(
            chosen.to_owned(),
            chosen_by,
            def.skills,
            def.sources,
            def.mcp,
            def.ivar_tools,
            def.on_demand,
        ),
    })
}

fn invalid_name(name: &str) -> Problem {
    Problem::new(
        "profile.invalid_name",
        name,
        format!(
            "`{name}` is not a profile name: use lowercase letters, digits, `-` and `_`, starting with a letter, at most {MAX_NAME} characters"
        ),
    )
}

/// `name` with what it extends folded in. A child narrows its parent.
fn apply_extends(
    name: &str,
    def: &Merged,
    all: &BTreeMap<String, Merged>,
    problems: &mut Vec<Problem>,
) -> Merged {
    let Some(extends) = &def.extends else {
        return def.clone();
    };
    let parent_name = extends.value.as_str();
    if parent_name == IMPLICIT {
        return def.clone();
    }
    if parent_name == name {
        problems.push(Problem::new(
            "profile.extends_cycle",
            name,
            "a profile cannot extend itself",
        ));
        return def.clone();
    }
    let Some(parent) = all.get(parent_name) else {
        problems.push(Problem::new(
            "profile.extends_unknown",
            name,
            format!("extends `{parent_name}`, which is not defined"),
        ));
        return def.clone();
    };
    if parent.extends.is_some() {
        problems.push(Problem::new(
            "profile.extends_depth",
            name,
            format!("extends `{parent_name}`, which extends another profile; `extends` goes one level deep"),
        ));
        return def.clone();
    }
    let mut own = def.clone();
    own.extends = None;
    let mut base = parent.clone();
    base.extends = None;
    narrow(
        base,
        &own,
        name,
        &format!("a profile extending `{parent_name}`"),
        problems,
    )
}

/// What can be refused without looking at the hall.
fn check_static(name: &str, def: &Merged, problems: &mut Vec<Problem>) {
    if let Some(groups) = &def.ivar_tools {
        for group in groups
            .value
            .iter()
            .filter(|g| !IVAR_TOOL_GROUPS.contains(&g.as_str()))
        {
            problems.push(Problem::new(
                "profile.unknown_ivar_tools",
                format!("{name}.ivar_tools"),
                format!(
                    "`{group}` is not an ivar tool group; known: {}",
                    IVAR_TOOL_GROUPS.join(", ")
                ),
            ));
        }
    }
    for d in &def.on_demand {
        check_deferral(name, &d.value, problems);
    }
    if let Some(sources) = &def.sources {
        let policy = format!("{CLASS_PREFIX}{}", SourceClass::Policy.as_str());
        if sources.value.names().contains(&policy) {
            problems.push(Problem::new(
                "profile.drops_policy",
                format!("{name}.sources"),
                "`policy` is never cut by a profile; remove it from the list",
            ));
        }
    }
}

/// What can be refused about a deferral without looking at the hall: the class
/// it names, and a decision that is not recorded in full.
fn check_deferral(profile: &str, d: &Deferral, problems: &mut Vec<Problem>) {
    let subject = format!("{profile}.on_demand");
    let policy = SourceClass::Policy.as_str().to_owned();
    let instruction = format!("{}:", SourceClass::Instruction.as_str());
    if d.source.starts_with(&policy) || d.source.starts_with(&format!("{CLASS_PREFIX}{policy}")) {
        problems.push(Problem::new(
            "profile.defers_policy",
            &subject,
            format!("`{}` is policy, which is never deferred", d.source),
        ));
    } else if !d.source.starts_with(&instruction) {
        problems.push(Problem::new(
            "profile.defers_non_instruction",
            &subject,
            format!(
                "`{}` is not an instruction source id (`{instruction}<path>`); only instructions can be deferred",
                d.source
            ),
        ));
    }
    let hex = d.version.chars().all(|c| c.is_ascii_hexdigit());
    if d.version.len() < MIN_VERSION || d.version.len() > 64 || !hex {
        problems.push(Problem::new(
            "profile.deferral_version",
            &subject,
            format!(
                "`{}` needs `version`: {MIN_VERSION} to 64 hex digits of the sha256 of the content decided about",
                d.source
            ),
        ));
    }
    for (field, value) in [
        ("decided_by", &d.decided_by),
        ("decided_at", &d.decided_at),
        ("reason", &d.reason),
    ] {
        if value.trim().is_empty() {
            problems.push(Problem::new(
                "profile.deferral_unrecorded",
                &subject,
                format!("the decision to defer `{}` has no `{field}`", d.source),
            ));
        }
    }
    let dated = d.decided_at.len() >= 10
        && d.decided_at.is_char_boundary(10)
        && d.decided_at[..10]
            .chars()
            .enumerate()
            .all(|(i, c)| match i {
                4 | 7 => c == '-',
                _ => c.is_ascii_digit(),
            });
    if !d.decided_at.trim().is_empty() && !dated {
        problems.push(Problem::new(
            "profile.deferral_unrecorded",
            &subject,
            format!(
                "`decided_at` of `{}` is not a date: use RFC 3339 or `YYYY-MM-DD`",
                d.source
            ),
        ));
    }
    if d.reason.contains("<!--") || d.reason.contains("-->") {
        problems.push(Problem::new(
            "profile.deferral_unrecorded",
            &subject,
            format!(
                "the reason to defer `{}` may not hold a comment marker",
                d.source
            ),
        ));
    }
}

/// The ids of the files `HALL.md` imports. They are in the inventory, but a
/// session view filters and defers only the regions of `HALL.md` itself.
const HALL_IMPORT_PREFIX: &str = "instruction:HALL.md@";

/// What exists in the hall, for [`check_known`].
#[derive(Debug, Clone, Default)]
pub struct World {
    pub skills: BTreeSet<String>,
    /// Source ids without a line range, with their class.
    pub sources: BTreeMap<String, SourceClass>,
    /// Every source id, region included, with its class: what a deferral names.
    pub regions: BTreeMap<String, SourceClass>,
    /// The hall's MCP server names.
    pub servers: BTreeSet<String>,
}

/// Report every name `profile` cites that the hall does not have, and every
/// source it removes that is protected. Called before the session starts.
#[must_use]
pub fn check_known(profile: &Resolved, world: &World) -> Vec<Problem> {
    let mut problems = Vec::new();
    let subject = |setting: &str| format!("{}.{setting}", profile.name);
    if let Some(skills) = &profile.skills {
        for skill in skills
            .value
            .names()
            .iter()
            .filter(|s| !world.skills.contains(*s))
        {
            problems.push(Problem::new(
                "profile.unknown_skill",
                subject("skills"),
                format!("skill `{skill}` ({}) is not in the hall", skills.origin),
            ));
        }
    }
    if let Some(sources) = &profile.sources {
        for entry in sources.value.names() {
            if entry.starts_with(HALL_IMPORT_PREFIX) {
                problems.push(Problem::new(
                    "profile.unknown_source",
                    subject("sources"),
                    format!(
                        "source `{entry}` ({}) is imported by `HALL.md`, which loads it with \
                         its `@` line: a profile cannot select it on its own",
                        sources.origin
                    ),
                ));
                continue;
            }
            let known = match entry.strip_prefix(CLASS_PREFIX) {
                Some(class) => SourceClass::ALL.iter().any(|c| c.as_str() == class),
                None => world.sources.contains_key(entry),
            };
            if !known {
                problems.push(Problem::new(
                    "profile.unknown_source",
                    subject("sources"),
                    format!(
                        "source `{entry}` ({}) is not in the inventory",
                        sources.origin
                    ),
                ));
            } else if let Some(class) = world.sources.get(entry)
                && class.is_protected()
            {
                problems.push(Problem::new(
                    "profile.drops_policy",
                    subject("sources"),
                    format!("`{entry}` holds policy, which a profile never cuts"),
                ));
            }
        }
    }
    for t in &profile.on_demand {
        let id = &t.value.source;
        if id.starts_with(HALL_IMPORT_PREFIX) {
            problems.push(Problem::new(
                "profile.unknown_source",
                subject("on_demand"),
                format!(
                    "source `{id}` ({}) is imported by `HALL.md` and cannot be deferred on \
                     its own: defer the `HALL.md#L…` region that holds its `@` line",
                    t.origin
                ),
            ));
            continue;
        }
        match world.regions.get(id) {
            None => problems.push(Problem::new(
                "profile.unknown_source",
                subject("on_demand"),
                format!("source `{id}` ({}) is not in the inventory", t.origin),
            )),
            Some(class) if class.is_protected() => problems.push(Problem::new(
                "profile.defers_policy",
                subject("on_demand"),
                format!("`{id}` is policy, which is never deferred"),
            )),
            Some(_) => {}
        }
    }
    for (server, selection) in &profile.mcp {
        if !world.servers.contains(server) {
            problems.push(Problem::new(
                "profile.unknown_server",
                subject(&format!("mcp.{server}")),
                format!(
                    "MCP server `{server}` ({}) is not in ivar.json",
                    selection.origin
                ),
            ));
        }
    }
    problems
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/context/profile.rs"]
mod tests;
