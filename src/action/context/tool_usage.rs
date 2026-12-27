//! Attributing recorded `session.tool` observations to the context inventory.
//!
//! Shared by `ivar doctor` (`context.unused`) and `ivar context usage`, so
//! both read one definition of "this call used that source".

use std::collections::{BTreeMap, BTreeSet};

use crate::action::context::inspect::{DoctorScan, SkillLocation};
use crate::action::memory::classify::{bash_skill_paths, tool_file_path};
use crate::domain::context::tool_filter::claude_name;
use crate::domain::context::{ContextSource, SourceClass, SourceId};
use crate::domain::mcp::McpServerDef;
use crate::domain::name::HallName;

/// Each alias resolves to one source group. An ambiguous alias supplies no
/// attribution, but a file path can still identify the exact source.
type UsageAliases<'a> = BTreeMap<String, Option<&'a str>>;

fn index_alias<'a>(aliases: &mut UsageAliases<'a>, alias: String, id: &'a str) {
    aliases
        .entry(alias)
        .and_modify(|previous| {
            if *previous != Some(id) {
                *previous = None;
            }
        })
        .or_insert(Some(id));
}

/// The source each source's use is attributed to. Sources joined by
/// `derived_from` or by `same_file_as` are one unit, in any order: its first
/// skill that is neither, else its first skill.
fn units<'a>(
    sources: &[&'a ContextSource],
    locations: &std::collections::HashMap<SourceId, SkillLocation>,
) -> BTreeMap<&'a SourceId, &'a SourceId> {
    let mut group: BTreeMap<&SourceId, &SourceId> =
        sources.iter().map(|s| (&s.id, &s.id)).collect();
    for source in sources {
        for other in [&source.derived_from, &source.same_file_as]
            .into_iter()
            .flatten()
        {
            if let (Some(&from), Some(&to)) = (group.get(&source.id), group.get(other))
                && from != to
            {
                for label in group.values_mut().filter(|label| **label == from) {
                    *label = to;
                }
            }
        }
    }
    let mut skills: Vec<&ContextSource> = sources
        .iter()
        .copied()
        .filter(|s| locations.contains_key(&s.id))
        .collect();
    skills.sort_by_key(|s| s.derived_from.is_some() || s.same_file_as.is_some());
    let mut first = BTreeMap::new();
    for skill in skills {
        if let Some(label) = group.get(&skill.id) {
            first.entry(*label).or_insert(&skill.id);
        }
    }
    group
        .into_iter()
        .filter_map(|(id, label)| Some((id, *first.get(label)?)))
        .collect()
}

/// The tool patterns a skill's `uses` front matter declares. Only exact
/// `mcp__<server>__<tool>` names and `mcp__<server>__*` count: a broader
/// pattern, or a generic tool such as `Bash`, would mark the skill used by
/// calls that have nothing to do with it.
pub(crate) fn declared_tools(catalog: &str) -> Vec<String> {
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Uses {
        One(String),
        Many(Vec<String>),
    }
    #[derive(serde::Deserialize, Default)]
    struct Front {
        uses: Option<Uses>,
    }
    let front: Front = crate::infra::frontmatter::parse(catalog).unwrap_or_default();
    let declared = match front.uses {
        Some(Uses::One(one)) => vec![one],
        Some(Uses::Many(many)) => many,
        None => Vec::new(),
    };
    declared
        .into_iter()
        .filter(|pattern| {
            let exact = pattern.strip_suffix('*').unwrap_or(pattern);
            let Some((server, tool)) = exact
                .strip_prefix("mcp__")
                .and_then(|rest| rest.split_once("__"))
            else {
                return false;
            };
            let glob = exact.len() != pattern.len();
            !server.is_empty() && !exact.contains('*') && (!tool.is_empty() || glob)
        })
        .collect()
}

#[derive(Default)]
pub(crate) struct UsageIndex<'a> {
    /// `(pattern, id)` for each tool a skill declares it uses.
    declared: Vec<(String, String)>,
    units: BTreeMap<&'a SourceId, &'a SourceId>,
    /// Source ids that count as one loaded unit, by the id that uses attribute to.
    pub candidates: BTreeMap<String, Vec<String>>,
    servers: BTreeMap<String, String>,
    /// Hall server name, by source id.
    server_names: BTreeMap<String, String>,
    skills: UsageAliases<'a>,
    paths: UsageAliases<'a>,
    fingerprints: UsageAliases<'a>,
}

impl<'a> UsageIndex<'a> {
    pub(crate) fn new(
        scan: &'a DoctorScan,
        sources: &[&'a ContextSource],
        hall: &HallName,
        servers: &[McpServerDef],
    ) -> Self {
        let mut index = Self::default();
        for server in servers {
            let id = SourceId::new(SourceClass::ToolSchema, &server.name).to_string();
            let claude = claude_name(&server.materialised_name(hall));
            index.servers.insert(claude.replace('-', "_"), id.clone());
            index.servers.insert(claude, id.clone());
            index.server_names.insert(id.clone(), server.name.clone());
            index.candidates.insert(id.clone(), vec![id]);
        }
        index.units = units(sources, &scan.skill_locations);
        let units = &index.units;
        let unit_of = |id| units.get(id).map_or(id, |unit| *unit);
        // A hook injects the skill, so its whole unit is used by construction,
        // whichever of its paths the hook names.
        let injected: BTreeSet<&SourceId> = scan.hook_injected.iter().map(unit_of).collect();
        for source in sources {
            let Some(location) = scan.skill_locations.get(&source.id) else {
                continue;
            };
            let Some(name) = location.path.parent().and_then(camino::Utf8Path::file_name) else {
                continue;
            };
            let unit = unit_of(&source.id);
            let id = unit.as_str();
            if !injected.contains(unit) {
                index
                    .candidates
                    .entry(id.to_owned())
                    .or_default()
                    .push(source.id.to_string());
            }
            for pattern in &location.uses {
                index.declared.push((pattern.clone(), id.to_owned()));
            }
            let skill = location.qualified_name.as_deref().unwrap_or(name);
            index_alias(&mut index.skills, skill.to_owned(), id);
            index_alias(&mut index.paths, source.origin.clone(), id);
            index_path(
                &mut index.paths,
                &mut index.fingerprints,
                &location.path,
                id,
            );
        }
        index
    }

    pub(super) fn direct(
        sources: &[&'a ContextSource],
        locations: &std::collections::HashMap<SourceId, SkillLocation>,
    ) -> Self {
        let mut index = Self {
            units: units(sources, locations),
            ..Self::default()
        };
        for source in sources {
            let Some(location) = locations.get(&source.id) else {
                continue;
            };
            let id = index.skill_unit(&source.id).as_str();
            let name = location.qualified_name.as_ref().or(location.name.as_ref());
            if let Some(name) = name {
                index_alias(&mut index.skills, name.clone(), id);
            }
            if location.qualified_name.is_none()
                && let Some(folder) = location.path.parent().and_then(camino::Utf8Path::file_name)
            {
                index_alias(&mut index.skills, folder.to_owned(), id);
            }
            index_alias(&mut index.paths, source.origin.clone(), id);
            index_path(
                &mut index.paths,
                &mut index.fingerprints,
                &location.path,
                id,
            );
        }
        index
    }

    pub(super) fn skill_unit(&self, id: &'a SourceId) -> &'a SourceId {
        self.units.get(id).copied().unwrap_or(id)
    }

    pub(super) fn add_skill_alias(
        &mut self,
        name: &str,
        path: &camino::Utf8Path,
        source: &'a SourceId,
    ) {
        let id = self.skill_unit(source).as_str();
        index_alias(&mut self.skills, name.to_owned(), id);
        index_path(&mut self.paths, &mut self.fingerprints, path, id);
    }

    pub(super) fn direct_skill(&self, importance: u8, body: &str) -> Option<String> {
        use crate::domain::observation::{Importance, ToolEffect};

        let call = RecordedTool::from_body(body);
        let tool = call.tool.as_deref()?;
        if importance == Importance::session_tool(ToolEffect::Failed).get()
            || (tool != "Skill" && importance != Importance::session_tool(ToolEffect::Reads).get())
        {
            return None;
        }
        let mut ids = BTreeSet::new();
        if tool == "Skill" {
            let skill = call.input.get("skill")?.as_str()?;
            Self::attribute_alias(&self.skills, skill, &mut ids);
        } else if matches!(tool, "Read" | "read" | "Bash" | "bash") {
            self.attribute_skill_call(&call, tool, &mut ids);
        }
        if ids.len() == 1 {
            ids.pop_first()
        } else {
            None
        }
    }

    /// What one recorded call used: its tool, the MCP server it reached and the
    /// inventory ids it exercised. An ambiguous alias attributes nothing.
    pub(crate) fn attribute(&self, body: &str) -> Attribution {
        let call = RecordedTool::from_body(body);
        let tool = call.tool.clone().unwrap_or_default();
        let mut attribution = Attribution {
            tool: tool.clone(),
            ..Attribution::default()
        };
        if let Some(rest) = tool.strip_prefix("mcp__") {
            let hall = rest.rmatch_indices("__").find_map(|(end, separator)| {
                let (server, tail) = rest.split_at(end);
                (tail.len() > separator.len())
                    .then(|| self.servers.get(server))
                    .flatten()
            });
            if let Some(id) = hall {
                attribution.ids.insert(id.clone());
                attribution.server = Some(
                    self.server_names
                        .get(id)
                        .cloned()
                        .unwrap_or_else(|| id.clone()),
                );
            } else {
                attribution.server = rest
                    .split("__")
                    .next()
                    .filter(|server| !server.is_empty())
                    .map(str::to_owned);
            }
        }
        for (pattern, id) in &self.declared {
            // Codex spells `mcp__server__tool` as `mcp_server_tool`.
            let single = pattern.replace("__", "_");
            let hit = |pattern: &str| {
                pattern
                    .strip_suffix('*')
                    .map_or(tool == pattern, |prefix| tool.starts_with(prefix))
            };
            if hit(pattern) || (pattern.starts_with("mcp__") && hit(&single)) {
                attribution.ids.insert(id.clone());
            }
        }
        self.attribute_skill_call(&call, &tool, &mut attribution.ids);
        attribution
    }

    fn attribute_skill_call(&self, call: &RecordedTool, tool: &str, ids: &mut BTreeSet<String>) {
        if tool == "Skill"
            && let Some(skill) = call.input.get("skill").and_then(serde_json::Value::as_str)
        {
            Self::attribute_alias(&self.skills, skill, ids);
        }
        if !call.skill_paths.is_empty() {
            for fingerprint in &call.skill_paths {
                Self::attribute_alias(&self.fingerprints, fingerprint, ids);
            }
            return;
        }
        for path in call
            .path
            .as_deref()
            .into_iter()
            .chain(tool_file_path(&call.input))
        {
            self.attribute_path(path, ids);
        }
        if matches!(tool, "Bash" | "bash")
            && let Some(command) = call
                .input
                .get("command")
                .and_then(serde_json::Value::as_str)
        {
            for path in bash_skill_paths(command) {
                self.attribute_path(&path, ids);
            }
        }
    }

    fn attribute_path(&self, path: &str, ids: &mut BTreeSet<String>) {
        Self::attribute_alias(&self.paths, path.strip_prefix("./").unwrap_or(path), ids);
    }

    fn attribute_alias(aliases: &UsageAliases<'_>, alias: &str, ids: &mut BTreeSet<String>) {
        if let Some(Some(id)) = aliases.get(alias) {
            ids.insert((*id).to_owned());
        }
    }
}

fn index_path<'a>(
    paths: &mut UsageAliases<'a>,
    fingerprints: &mut UsageAliases<'a>,
    path: &camino::Utf8Path,
    id: &'a str,
) {
    index_alias(paths, path.to_string(), id);
    let real = crate::infra::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    index_alias(paths, real.to_string(), id);
    index_alias(
        fingerprints,
        crate::domain::context::content_hash(real.as_str().as_bytes()),
        id,
    );
}

/// What a recorded tool call used.
#[derive(Debug, Default)]
pub(crate) struct Attribution {
    /// The raw tool name; empty when the body names none.
    pub tool: String,
    /// The MCP server the call reached: the hall server's name, or the name
    /// the harness gave a server outside the hall.
    pub server: Option<String>,
    /// Inventory ids the call used.
    pub ids: BTreeSet<String>,
}

#[derive(Default)]
struct RecordedTool {
    tool: Option<String>,
    skill_paths: Vec<String>,
    path: Option<String>,
    input: serde_json::Value,
}

impl RecordedTool {
    fn from_body(body: &str) -> Self {
        use serde::Deserializer as _;

        let mut call = Self::default();
        // Capture can truncate large observations. Keep complete top-level
        // fields encountered before the cut, without searching nested text.
        let _ = serde_json::Deserializer::from_str(body).deserialize_map(&mut call);
        call
    }
}

impl<'de> serde::de::Visitor<'de> for &mut RecordedTool {
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a recorded tool call")
    }

    fn visit_map<M: serde::de::MapAccess<'de>>(self, mut fields: M) -> Result<(), M::Error> {
        while let Some(key) = fields.next_key::<std::borrow::Cow<'de, str>>()? {
            match key.as_ref() {
                "tool" => self.tool = fields.next_value()?,
                "skill_paths" => self.skill_paths = fields.next_value()?,
                "path" => {
                    // Older observations can store non-string path arguments.
                    let path: serde_json::Value = fields.next_value()?;
                    self.path = path.as_str().map(str::to_owned);
                }
                "input" => self.input = fields.next_value()?,
                _ => {
                    fields.next_value::<serde::de::IgnoredAny>()?;
                }
            }
        }
        Ok(())
    }
}
