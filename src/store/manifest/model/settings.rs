use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;

use super::{Error, Manifest};
use crate::domain::agent::spec::{NotifyTarget, parse_notify_target};
use crate::domain::context::profile::{Layer, ProfileDef};
use crate::domain::coordination::DEFAULT_TTL_DAYS;

/// Which hall-root directories `ivar graph index` keeps in the graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Graph {
    /// Hall-relative directories, normalised and sorted.
    pub(super) paths: Vec<String>,
}

impl Graph {}

/// The one directory of `.ivar` a graph path may name: the hall's committed skills.
const HALL_SKILLS_DIR: &str = "skills";

pub(crate) fn normalise_graph_path(raw: &str) -> Result<String, Error> {
    let invalid = |reason: &str| Error::InvalidGraphPath {
        path: raw.to_owned(),
        reason: reason.to_owned(),
    };
    let trimmed = raw.trim();
    if trimmed.starts_with('/') {
        return Err(invalid("must be relative to the hall root"));
    }
    if trimmed.contains('\\') {
        return Err(invalid("use `/` as the separator"));
    }
    let components: Vec<&str> = trimmed
        .split('/')
        .filter(|c| !c.is_empty() && *c != ".")
        .collect();
    if components.is_empty() {
        return Err(invalid("the hall root itself cannot be a graph path"));
    }
    if components.contains(&"..") {
        return Err(invalid("must not leave the hall root"));
    }
    if components.first() == Some(&".ivar") && components.get(1) != Some(&HALL_SKILLS_DIR) {
        return Err(invalid(
            "`.ivar` is ivar's own state; only `.ivar/skills`, the hall's committed skills, can be indexed",
        ));
    }
    Ok(components.join("/"))
}

/// How `ivar` treats the hall's session memory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct MemorySettings {
    /// Whether session hooks record Observations. On unless set to `false`.
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    capture: bool,
    /// Days an open handoff or a pending message stays visible. 7 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handoff_ttl_days: Option<NonZeroU32>,
    /// `NNN-` numbers of `docs/memory/update/` whose collision `ivar memory lint` accepts. Empty when absent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    accepted_update_numbers: Vec<u32>,
}

/// How `ivar` treats what it learns about the hall's agent context.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ContextSettings {
    /// Whether token usage is imported from harness logs. On unless set to `false`.
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    telemetry: bool,
    /// An advisory budget for the initial context: `window_tokens`, `initial_percent` (15 when absent) and `classes`, tokens per class. Read by `ivar doctor`, which reports an invalid one as a finding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    budget: Option<serde_json::Value>,
    /// Findings `ivar doctor` leaves out: each entry needs a `code`, a `scope` (a subject, or a prefix ending in `*`) and a `reason`. `policy` and security findings cannot be suppressed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    suppressions: Vec<serde_json::Value>,
    /// A local gateway whose usage totals are imported as a separate, unattributed source. Off when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    gateway: Option<GatewayKind>,
    /// Where the gateway keeps its database; the gateway's default when absent. Only read with `gateway`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    /// Named context profiles, by name. `all` is implicit and cannot be defined. A user narrows or extends them in the gitignored `.ivar/local.json`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    profiles: BTreeMap<String, ProfileDef>,
    /// The profile a session uses when nobody names one. `all` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default_profile: Option<String>,
}

/// The gateways whose usage ivar can import.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum GatewayKind {
    /// OmniRouter, read from its local SQLite database.
    Omnirouter,
}

/// The opt-in gateway of a hall.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayConfig {
    pub kind: GatewayKind,
    /// `context.path`, as written.
    pub path: Option<String>,
}

/// How `ivar` treats the hall's scheduled agents as a whole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct AgentSettings {
    /// Where to announce a failed provider preflight or a blocked run: an `http(s)://` URL that receives a JSON summary, or `telegram:<chat_id>`; the same values an agent's `notify` takes. Absent means nobody is told beyond each agent's own `notify`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    problem_notify: Option<String>,
}

impl AgentSettings {
    pub(super) fn validate(&self) -> Result<(), Error> {
        match self.problem_notify.as_deref().map(parse_notify_target) {
            Some(Err(reason)) => Err(Error::InvalidProblemNotify {
                value: self.problem_notify.clone().unwrap_or_default(),
                reason,
            }),
            _ => Ok(()),
        }
    }
}

/// How `ivar` delivers the hall's skills.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SkillSettings {
    /// Whether every enabled hall skill is linked into the hall root's provider skill dirs (`.claude/skills`, `.agents/skills`), so a thread opened there without a session sees it. Off unless set to `true`. A profile's `skills` filter does not hide what is exposed there.
    #[serde(default, skip_serializing_if = "is_disabled")]
    pub(super) expose_at_root: bool,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_disabled(value: &bool) -> bool {
    !*value
}

/// The default of every on-unless-disabled switch in `ivar.json`.
pub(super) const fn enabled() -> bool {
    true
}

/// Whether a switch is at its default, so that serialising leaves it out.
#[allow(clippy::trivially_copy_pass_by_ref)]
pub(super) const fn is_enabled(switch: &bool) -> bool {
    *switch
}

/// The largest number a 3-digit `NNN-` prefix carries.
const MAX_UPDATE_NUMBER: u32 = 999;

impl MemorySettings {
    pub(super) fn validate(&self) -> Result<(), Error> {
        match self
            .accepted_update_numbers
            .iter()
            .find(|number| **number > MAX_UPDATE_NUMBER)
        {
            Some(&number) => Err(Error::InvalidAcceptedUpdateNumber { number }),
            None => Ok(()),
        }
    }

    /// `None` when every field is at its default, so the `memory` key disappears.
    /// The accepted numbers are sorted and deduplicated.
    fn normalised(mut self) -> Option<Self> {
        self.accepted_update_numbers.sort_unstable();
        self.accepted_update_numbers.dedup();
        (!self.capture
            || self.handoff_ttl_days.is_some()
            || !self.accepted_update_numbers.is_empty())
        .then_some(self)
    }
}

impl Manifest {
    /// Where `agents.problem_notify` sends a failed preflight or a blocked run;
    /// `None` when `ivar.json` sets none.
    #[must_use]
    pub fn agent_problem_notify(&self) -> Option<NotifyTarget> {
        let value = self.agents.as_ref()?.problem_notify.as_deref()?;
        parse_notify_target(value).ok()
    }

    /// Whether token usage is imported; on unless the hall opted out.
    #[must_use]
    pub fn context_telemetry(&self) -> bool {
        self.context
            .as_ref()
            .is_none_or(|settings| settings.telemetry)
    }

    /// The raw `context.budget` object, parsed by `ivar doctor` so a bad one is
    /// a finding and not an unreadable manifest.
    #[must_use]
    pub fn context_budget(&self) -> Option<&serde_json::Value> {
        self.context.as_ref()?.budget.as_ref()
    }

    /// The raw `context.suppressions` entries.
    #[must_use]
    pub fn context_suppressions(&self) -> &[serde_json::Value] {
        self.context
            .as_ref()
            .map_or(&[], |settings| settings.suppressions.as_slice())
    }

    /// The gateway `context.gateway` opts into; `None` unless the hall named one.
    #[must_use]
    pub fn context_gateway(&self) -> Option<GatewayConfig> {
        let settings = self.context.as_ref()?;
        Some(GatewayConfig {
            kind: settings.gateway?,
            path: settings.path.clone().filter(|p| !p.trim().is_empty()),
        })
    }

    /// The hall layer of context profiles: what `ivar.json` declares and which
    /// profile it makes the default.
    #[must_use]
    pub fn context_profiles(&self) -> Layer {
        self.context
            .as_ref()
            .map_or_else(Layer::default, |settings| Layer {
                profiles: settings.profiles.clone(),
                default: settings.default_profile.clone(),
            })
    }

    /// Whether session hooks record Observations; on unless the hall opted out.
    #[must_use]
    pub fn memory_capture(&self) -> bool {
        self.memory.as_ref().is_none_or(|settings| settings.capture)
    }

    /// Days an open handoff or a pending message stays visible.
    #[must_use]
    pub fn memory_handoff_ttl_days(&self) -> u32 {
        self.memory
            .as_ref()
            .and_then(|settings| settings.handoff_ttl_days)
            .map_or(DEFAULT_TTL_DAYS, NonZeroU32::get)
    }

    /// The update numbers whose duplicate `ivar memory lint` accepts.
    #[must_use]
    pub fn memory_accepted_update_numbers(&self) -> &[u32] {
        self.memory
            .as_ref()
            .map_or(&[], |settings| settings.accepted_update_numbers.as_slice())
    }

    /// Return a new `Manifest` with memory capture switched on or off. A
    /// `memory` key left at its defaults is dropped, so a hall that never
    /// opted out stays byte-identical.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] if the rebuilt manifest fails validation.
    pub fn with_memory_capture(&self, enabled: bool) -> Result<Self, Error> {
        let mut manifest = self.rebuild(self.providers.clone(), self.repos.clone())?;
        manifest.memory = MemorySettings {
            capture: enabled,
            handoff_ttl_days: self
                .memory
                .as_ref()
                .and_then(|settings| settings.handoff_ttl_days),
            accepted_update_numbers: self.memory_accepted_update_numbers().to_vec(),
        }
        .normalised();
        manifest.validate()?;
        Ok(manifest)
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/store/manifest/memory.rs"]
mod tests;
