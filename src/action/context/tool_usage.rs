//! Attributing recorded `session.tool` observations to the context inventory.
//!
//! Shared by `ivar doctor` (`context.unused`) and `ivar context usage`, so
//! both read one definition of "this call used that source".

use std::collections::{BTreeMap, BTreeSet};

use crate::action::context::inspect::DoctorScan;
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

/// The source a skill's use is attributed to: the first of the sources that are
/// one file, then the one it is a copy of.
fn unit<'a>(
    source: &'a ContextSource,
    sources: &[&'a ContextSource],
    scan: &DoctorScan,
) -> &'a SourceId {
    let first = source
        .same_file_as
        .as_ref()
        .and_then(|id| sources.iter().find(|s| s.id == *id))
        .map_or(source, |found| *found);
    first
        .derived_from
        .as_ref()
        .filter(|id| scan.skill_locations.contains_key(*id))
        .unwrap_or(&first.id)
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
        for source in sources {
            let Some(location) = scan.skill_locations.get(&source.id) else {
                continue;
            };
            let Some(name) = location.path.parent().and_then(camino::Utf8Path::file_name) else {
                continue;
            };
            let id = unit(source, sources, scan).as_str();
            // A hook injects the skill: it is used by construction.
            if !scan.hook_injected.contains(&source.id) {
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
            index_alias(&mut index.paths, location.path.to_string(), id);
            let real = crate::infra::fs::canonicalize(&location.path)
                .unwrap_or_else(|_| location.path.clone());
            index_alias(&mut index.paths, real.to_string(), id);
            index_alias(
                &mut index.fingerprints,
                crate::domain::context::content_hash(real.as_str().as_bytes()),
                id,
            );
        }
        index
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
        if tool == "Skill"
            && let Some(skill) = call.input.get("skill").and_then(serde_json::Value::as_str)
        {
            Self::attribute_alias(&self.skills, skill, &mut attribution.ids);
        }
        if !call.skill_paths.is_empty() {
            for fingerprint in &call.skill_paths {
                Self::attribute_alias(&self.fingerprints, fingerprint, &mut attribution.ids);
            }
            return attribution;
        }
        for path in call
            .path
            .as_deref()
            .into_iter()
            .chain(tool_file_path(&call.input))
        {
            self.attribute_path(path, &mut attribution.ids);
        }
        if matches!(tool.as_str(), "Bash" | "bash")
            && let Some(command) = call
                .input
                .get("command")
                .and_then(serde_json::Value::as_str)
        {
            for path in bash_skill_paths(command) {
                self.attribute_path(&path, &mut attribution.ids);
            }
        }
        attribution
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
