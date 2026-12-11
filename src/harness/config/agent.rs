//! Native agent definitions: one file per context profile, in each harness's
//! own format.
//!
//! - **Claude Code**: `.claude/agents/ivar-<profile>.md`, Markdown with YAML
//!   frontmatter. `disallowedTools` carries the MCP tools the agent does not
//!   see. A server `allow` list and skills have no native spelling there (the
//!   `skills` field preloads skills, it does not hide any), so they are left
//!   out, never approximated.
//! - **Codex**: `.codex/agents/ivar-<profile>.toml`, with `enabled_tools` /
//!   `disabled_tools` on the server's table and `[[skills.config]]` entries
//!   disabling the skills the agent does not see.
//!
//! ivar owns the `ivar-*` files that carry its marker line, and only those:
//! one without it is the user's, kept as it is, and so is every file that
//! does not start with `ivar-`. A file whose agent is gone is removed on the
//! next materialisation. Both bodies carry the hall's policy.
//!
//! The formats are described by each harness's documentation and are not
//! runtime-verified. A definition is visibility, not permission: the guard
//! still decides what runs.

use std::fmt::Write as _;

use camino::{Utf8Path, Utf8PathBuf};
use toml_edit::{ArrayOfTables, DocumentMut, Table, value};

use crate::domain::context::agent::{Agent, PREFIX};
use crate::domain::context::profile::Selection;
use crate::domain::context::tool_filter::claude_rule;
use crate::infra::fs;

use super::Error;

/// The marker line prefix of a Markdown agent.
const MD_MARKER: &str = "<!-- ivar:generated";
/// The marker line prefix of a TOML agent.
const TOML_MARKER: &str = "# ivar:generated";

/// What [`sync`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Synced {
    /// Agent names written (created or changed).
    pub written: Vec<String>,
    /// Agent names whose file was removed because the profile is gone.
    pub removed: Vec<String>,
    /// Agent names whose file exists and is not ivar's, so was left alone.
    pub conflicts: Vec<String>,
}

/// The Claude Code agent file for `agent`, and the servers whose `allow` list
/// it cannot express.
#[must_use]
pub(crate) fn claude(agent: &Agent) -> (String, Vec<String>) {
    let mut denied = Vec::new();
    let mut unsupported = Vec::new();
    for filter in &agent.filters {
        match &filter.selection {
            Selection::Deny(names) => {
                denied.extend(names.iter().map(|tool| claude_rule(&filter.server, tool)));
            }
            Selection::Allow(_) => unsupported.push(filter.server.clone()),
        }
    }
    denied.sort();
    denied.dedup();
    let quote = |text: &str| serde_json::Value::String(text.to_owned()).to_string();
    let mut out = format!(
        "---\nname: {}\ndescription: {}\n",
        quote(&agent.name),
        quote(&agent.description)
    );
    if !denied.is_empty() {
        let _ = writeln!(out, "disallowedTools: {}", serde_json::Value::from(denied));
    }
    let _ = write!(
        out,
        "---\n{MD_MARKER} profile={} -->\n\n{}",
        quote(&agent.profile),
        body(agent)
    );
    (out, unsupported)
}

/// The Codex agent file for `agent`. `disabled_skills` are the `SKILL.md`
/// paths of the skills it does not see.
///
#[must_use]
pub(crate) fn codex(agent: &Agent, disabled_skills: &[Utf8PathBuf]) -> String {
    let mut doc = DocumentMut::new();
    doc.insert("name", value(agent.name.as_str()));
    doc.insert("description", value(agent.description.as_str()));
    doc.insert("developer_instructions", value(body(agent)));
    if !agent.filters.is_empty() {
        let mut servers = Table::new();
        servers.set_implicit(true);
        for filter in &agent.filters {
            let (key, names) = match &filter.selection {
                Selection::Allow(names) => ("enabled_tools", names),
                Selection::Deny(names) => ("disabled_tools", names),
            };
            let mut array = toml_edit::Array::new();
            for name in names {
                array.push(name.as_str());
            }
            let mut table = Table::new();
            table.insert(key, value(array));
            servers.insert(&filter.server, toml_edit::Item::Table(table));
        }
        doc.insert("mcp_servers", toml_edit::Item::Table(servers));
    }
    if !disabled_skills.is_empty() {
        let mut configs = ArrayOfTables::new();
        for path in disabled_skills {
            let mut table = Table::new();
            table.insert("path", value(path.as_str()));
            table.insert("enabled", value(false));
            configs.push(table);
        }
        let mut skills = Table::new();
        skills.set_implicit(true);
        skills.insert("config", toml_edit::Item::ArrayOfTables(configs));
        doc.insert("skills", toml_edit::Item::Table(skills));
    }
    format!(
        "{TOML_MARKER} profile={}\n{doc}",
        serde_json::Value::String(agent.profile.clone())
    )
}

/// The agent's instructions: what it is, and the hall's policy, which every
/// agent carries.
fn body(agent: &Agent) -> String {
    let mut out = format!(
        "You run with the ivar context profile `{}`, which narrows the session's context. \
         Hidden tools are not blocked: the guard still decides what may run.\n\n",
        agent.profile
    );
    if agent.policy.is_empty() {
        out.push_str(
            "The hall's instructions, all of them policy, are loaded from the hall root.\n",
        );
    } else {
        out.push_str(&agent.policy);
    }
    out
}

/// Make the `ivar-*` files of `dir` (files ending in `extension`) exactly
/// `desired` (`(agent name, file content)`), leaving everything else alone.
///
/// # Errors
///
/// Returns [`Error`] if the directory cannot be read or a file written or
/// removed.
pub(crate) fn sync(
    dir: &Utf8Path,
    extension: &str,
    desired: &[(String, String)],
) -> Result<Synced, Error> {
    let io = |path: &Utf8Path| {
        let path = path.to_path_buf();
        move |source| Error::Artifact { path, source }
    };
    let mut synced = Synced::default();
    if !desired.is_empty() {
        fs::ensure_dir(dir).map_err(io(dir))?;
    }
    for (name, content) in desired {
        let path = dir.join(format!("{name}.{extension}"));
        match fs::read_text(&path).map_err(io(&path))? {
            Some(existing) if !is_ours(&existing) => synced.conflicts.push(name.clone()),
            Some(existing) if existing == *content => {}
            _ => {
                fs::write_text(&path, content).map_err(io(&path))?;
                synced.written.push(name.clone());
            }
        }
    }
    if !fs::is_dir(dir).map_err(io(dir))? {
        return Ok(synced);
    }
    for path in fs::read_dir(dir).map_err(io(dir))? {
        let Some(stem) = path
            .file_name()
            .and_then(|f| f.strip_suffix(&format!(".{extension}")))
            .filter(|stem| stem.starts_with(PREFIX))
        else {
            continue;
        };
        if desired.iter().any(|(name, _)| name == stem) || !fs::is_file(&path).map_err(io(&path))? {
            continue;
        }
        if fs::read_text(&path)
            .map_err(io(&path))?
            .is_some_and(|text| is_ours(&text))
        {
            fs::remove_file(&path).map_err(io(&path))?;
            synced.removed.push(stem.to_owned());
        }
    }
    Ok(synced)
}

fn is_ours(text: &str) -> bool {
    text.lines()
        .any(|line| line.starts_with(MD_MARKER) || line.starts_with(TOML_MARKER))
}

#[cfg(test)]
#[path = "../../../tests/unit/harness/config/agent.rs"]
mod tests;
