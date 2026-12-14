use crate::action::memory::classify::{bash_skill_paths, tool_file_path};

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

#[derive(Default)]
struct UsageIndex<'a> {
    candidates: BTreeMap<String, Vec<String>>,
    servers: BTreeMap<String, String>,
    skills: UsageAliases<'a>,
    paths: UsageAliases<'a>,
    fingerprints: UsageAliases<'a>,
}

impl<'a> UsageIndex<'a> {
    fn new(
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
            index.candidates.insert(id.clone(), vec![id]);
        }
        for source in sources {
            let Some(location) = scan.skill_locations.get(&source.id) else {
                continue;
            };
            let Some(name) = location.path.parent().and_then(camino::Utf8Path::file_name) else {
                continue;
            };
            let id = source
                .derived_from
                .as_ref()
                .filter(|id| scan.skill_locations.contains_key(*id))
                .unwrap_or(&source.id)
                .as_str();
            index
                .candidates
                .entry(id.to_owned())
                .or_default()
                .push(source.id.to_string());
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

    fn record(&self, body: &str, used: &mut BTreeSet<String>) {
        let call = RecordedTool::from_body(body);
        let tool = call.tool.as_deref().unwrap_or_default();
        if let Some(tool) = tool.strip_prefix("mcp__")
            && let Some(id) = tool.rmatch_indices("__").find_map(|(end, separator)| {
                let (server, rest) = tool.split_at(end);
                (rest.len() > separator.len())
                    .then(|| self.servers.get(server))
                    .flatten()
            })
            && !used.contains(id)
        {
            used.insert(id.clone());
        }
        if tool == "Skill"
            && let Some(skill) = call.input.get("skill").and_then(serde_json::Value::as_str)
        {
            Self::record_alias(&self.skills, skill, used);
        }
        if !call.skill_paths.is_empty() {
            for fingerprint in &call.skill_paths {
                Self::record_alias(&self.fingerprints, fingerprint, used);
            }
            return;
        }
        for path in call
            .path
            .as_deref()
            .into_iter()
            .chain(tool_file_path(&call.input))
        {
            self.record_path(path, used);
        }
        if matches!(tool, "Bash" | "bash")
            && let Some(command) = call
                .input
                .get("command")
                .and_then(serde_json::Value::as_str)
        {
            for path in bash_skill_paths(command) {
                self.record_path(&path, used);
            }
        }
    }

    fn record_path(&self, path: &str, used: &mut BTreeSet<String>) {
        Self::record_alias(&self.paths, path.strip_prefix("./").unwrap_or(path), used);
    }

    fn record_alias(aliases: &UsageAliases<'_>, alias: &str, used: &mut BTreeSet<String>) {
        if let Some(Some(id)) = aliases.get(alias)
            && !used.contains(*id)
        {
            used.insert((*id).to_owned());
        }
    }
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
