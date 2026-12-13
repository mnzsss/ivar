use crate::infra::proc::Command;
use crate::providers::{Capabilities, LaunchContract};

const CAPABILITIES: Capabilities = Capabilities {
    supports_resume: true,
    supports_review: true,
    interactive: true,
    initial_prompt: true,
    resume_prompt: true,
};

const CONTRACT: LaunchContract = LaunchContract {
    binary: "claude",
    capabilities: CAPABILITIES,
};

#[must_use]
pub const fn contract() -> LaunchContract {
    CONTRACT
}

/// Claude's launch argv.
///
/// `mcp_allowlist` is serialised into `--settings` under the
/// `enabledMcpjsonServers` key, approving the hall's servers for this
/// process. `ivar sync` writes the same list into the hall's
/// `.claude/settings.json` for `claude` started outside Ivar; the flag keeps
/// an Ivar launch independent of that file's state. The flag is never
/// omitted — an empty list is passed explicitly so that a hall declaring no
/// MCP servers approves none.
///
/// The names arrive already sorted and deduplicated; this function passes
/// them through as given.
pub fn start_command(resume: bool, mcp_allowlist: &[String]) -> Command {
    let mut command = Command::new(CONTRACT.binary);
    if resume {
        command = command.arg("--continue");
    }
    let settings = serde_json::json!({ "enabledMcpjsonServers": mcp_allowlist });
    command.arg("--settings").arg(settings.to_string())
}

/// Claude's positional prompt, after `--` so leading dashes stay text.
#[must_use]
pub fn prompt_args(prompt: &str) -> Vec<String> {
    vec!["--".to_owned(), prompt.to_owned()]
}

/// Where `ANTHROPIC_BASE_URL` is already set: the environment, or `env` in a
/// settings file of the user's Claude config dir or of a `.claude` dir under
/// one of `dirs`.
pub(crate) fn base_url_conflict(dirs: &[camino::Utf8PathBuf]) -> Option<String> {
    if std::env::var_os("ANTHROPIC_BASE_URL").is_some_and(|url| !url.is_empty()) {
        return Some("the `ANTHROPIC_BASE_URL` environment variable".to_owned());
    }
    let mut files = Vec::new();
    if let Ok(config) = super::auth::config_dir() {
        files.push(config.join("settings.json"));
        files.push(config.join("settings.local.json"));
    }
    for dir in dirs {
        files.push(dir.join(".claude").join("settings.json"));
        files.push(dir.join(".claude").join("settings.local.json"));
    }
    files.into_iter().find_map(|file| {
        let text = crate::infra::fs::read_text(&file).ok().flatten()?;
        let settings = serde_json::from_str::<serde_json::Value>(&text).ok()?;
        let url = settings.get("env")?.get("ANTHROPIC_BASE_URL")?;
        url.as_str()
            .is_none_or(|url| !url.is_empty())
            .then(|| format!("`env.ANTHROPIC_BASE_URL` in `{file}`"))
    })
}
