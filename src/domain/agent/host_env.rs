//! The whole environment of a `runtime: host` run: built from nothing, so a
//! credential the parent holds reaches the tool only when it is listed here.

use std::collections::BTreeMap;

use camino::Utf8Path;

use super::tool::Tool;

const KEPT: &[&str] = &["PATH", "HOME", "USER", "LOGNAME", "LANG"];

fn is_kept(key: &str) -> bool {
    KEPT.contains(&key) || key.starts_with("LC_")
}

pub fn host_env(
    parent: &[(String, String)],
    tmpdir: &str,
    extra: &BTreeMap<String, String>,
    secrets: &[(String, String)],
    tool: Tool,
    state: &Utf8Path,
) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = parent
        .iter()
        .filter(|(key, _)| is_kept(key))
        .cloned()
        .collect();
    env.extend(
        [
            // Node reads TMPDIR, then TMP, then TEMP; other tools pick one of them.
            ("TMPDIR", tmpdir),
            ("TMP", tmpdir),
            ("TEMP", tmpdir),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_TERMINAL_PROMPT", "0"),
            // An empty helper resets the list, so a repo-level `credential.helper` never runs.
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", "credential.helper"),
            ("GIT_CONFIG_VALUE_0", ""),
        ]
        .map(|(k, v)| (k.to_owned(), v.to_owned())),
    );
    env.retain(|(key, _)| !extra.contains_key(key));
    env.extend(extra.iter().map(|(k, v)| (k.clone(), v.clone())));
    env.extend(secrets.iter().cloned());
    env.extend(tool.env());
    env.extend(tool.state_env(state));
    // A run is never a person's chat: no update offer, whatever the parent set.
    env.retain(|(k, _)| k != "IVAR_NO_UPDATE_CHECK");
    env.push(("IVAR_NO_UPDATE_CHECK".to_owned(), "1".to_owned()));
    env
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/agent/host_env.rs"]
mod tests;
