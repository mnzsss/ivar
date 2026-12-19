//! Conservative projections of the information a provider can use to select
//! an inventoried skill. A filesystem walk alone does not prove a CLI loaded
//! that catalog, so unknown exposure stays explicit.

use serde::{Deserialize, Serialize};

use crate::action::context::scan::Scan;
use crate::domain::provider::Provider;

#[derive(Debug, Clone, Serialize)]
pub struct SelectionRow {
    pub source_id: String,
    pub provider: Provider,
    pub version: Option<String>,
    pub configuration: Option<String>,
    pub name: Option<String>,
    pub qualified_name: Option<String>,
    pub location: String,
    pub description: Option<String>,
    pub descriptions_visible: Option<bool>,
    pub implicit: Option<bool>,
    pub budget: Option<String>,
    pub exposure: &'static str,
    pub reason: String,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct Metadata {
    pub(super) name: Option<String>,
    pub(super) description: Option<String>,
    agents: Option<AgentMetadata>,
}

#[derive(Debug, Default, Deserialize)]
struct AgentMetadata {
    policy: Option<InvocationPolicy>,
}

#[derive(Debug, Default, Deserialize)]
struct InvocationPolicy {
    allow_implicit_invocation: Option<bool>,
}

pub(super) fn project(scan: &Scan, providers: &[Provider], full: bool) -> Vec<SelectionRow> {
    let mut out = Vec::new();
    for item in scan.items.iter().filter(|item| {
        item.path
            .as_ref()
            .is_some_and(|p| p.file_name() == Some("SKILL.md"))
    }) {
        let catalog = item
            .parts
            .iter()
            .find(|(part, _)| *part == crate::domain::context::Part::Catalog)
            .map_or("", |(_, text)| text.as_str());
        let mut metadata =
            crate::infra::frontmatter::parse::<Metadata>(catalog).unwrap_or_default();
        if let Some(skill_dir) = item.path.as_ref().and_then(|path| path.parent()) {
            let yaml_path = skill_dir.join("agents/openai.yaml");
            if let Ok(Some(yaml)) = crate::infra::fs::read_text(&yaml_path)
                && let Ok(ui) = serde_saphyr::from_str::<AgentMetadata>(&yaml)
            {
                metadata.agents = Some(ui);
            }
        }
        let directory = item
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .and_then(|p| p.file_name())
            .unwrap_or_default();
        for provider in providers {
            let codex = *provider == Provider::Codex;
            let descriptions_visible = if codex {
                crate::domain::context::selection::selection_mode(None, None)
                    .map(|names_only| !names_only)
            } else {
                None
            };
            out.push(SelectionRow {
                source_id: if full { item.source.id.to_string() } else { masked_source_id(item.source.id.as_str()) },
                provider: *provider,
                version: None,
                configuration: None,
                name: metadata.name.clone(),
                qualified_name: scan.plugin_skills.get(&item.source.id).cloned(),
                location: if full { item.path.as_ref().map_or_else(|| masked_location(&item.source.origin), ToString::to_string) } else { masked_location(&item.source.origin) },
                description: metadata.description.clone(),
                descriptions_visible,
                implicit: if codex { metadata.agents.as_ref().and_then(|a| a.policy.as_ref()).and_then(|p| p.allow_implicit_invocation) } else { None },
                budget: codex.then(|| "Codex CLI default: 2% of context window or 8,000 characters when unknown; configured skills.max_context_tokens is unknown".to_owned()),
                exposure: "unknown",
                reason: format!("CLI version, trusted configuration, profile visibility and effective catalog are not confirmed; directory is `{directory}`"),
            });
        }
    }
    out.sort_by(|a, b| (&a.provider, &a.source_id).cmp(&(&b.provider, &b.source_id)));
    out
}

fn masked_location(origin: &str) -> String {
    if !origin.starts_with('/') {
        return origin.to_owned();
    }
    for marker in [
        ".agents/skills/",
        ".claude/skills/",
        ".codex/skills/",
        ".omp/skills/",
    ] {
        if let Some((_, tail)) = origin.rsplit_once(marker) {
            return format!("{marker}{tail}");
        }
    }
    "<external skill path>".to_owned()
}

fn masked_source_id(id: &str) -> String {
    let Some((class, origin)) = id.split_once(':') else {
        return id.to_owned();
    };
    if origin.starts_with('/') {
        format!("{class}:{}", masked_location(origin))
    } else {
        id.to_owned()
    }
}
