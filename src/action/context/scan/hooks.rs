//! Which skills a `SessionStart` hook injects. Static only: hook commands are
//! never run, so a script that builds the path at run time is not seen.

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::Value;

use super::Walker;
use crate::domain::context::SourceId;
use crate::infra::fs;

/// Commands of the `SessionStart` hooks in a settings or hooks document. It
/// holds the events either at the top or under a `hooks` key.
pub(super) fn session_start_commands(document: &Value) -> Vec<String> {
    let events = document.get("hooks").unwrap_or(document);
    let Some(groups) = events.get("SessionStart").and_then(Value::as_array) else {
        return Vec::new();
    };
    groups
        .iter()
        .flat_map(|group| {
            let nested = group.get("hooks").and_then(Value::as_array);
            nested.into_iter().flatten().chain([group])
        })
        .filter_map(|hook| hook.get("command")?.as_str().map(str::to_owned))
        .collect()
}

/// The largest script a hook command is followed into.
const MAX_SCRIPT_BYTES: u64 = 64 * 1024;

/// The largest settings file read for its hooks.
const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;

/// Whether `path` looks like a script: not a dotfile, and either without an
/// extension or with a shell or interpreter one.
fn is_plain_script(path: &Utf8Path) -> bool {
    let hidden = path.file_name().is_none_or(|name| name.starts_with('.'));
    let known = path.extension().is_none_or(|ext| {
        matches!(
            ext,
            "sh" | "bash" | "zsh" | "py" | "js" | "mjs" | "cjs" | "ts" | "rb" | "pl"
        )
    });
    !hidden && known
}

/// Whether `text` names `dir`, as a path of its own and not a prefix of a
/// longer name.
fn names_dir(text: &str, dir: &str) -> bool {
    text.match_indices(dir).any(|(at, _)| {
        text[at + dir.len()..]
            .chars()
            .next()
            .is_none_or(|next| !(next.is_alphanumeric() || matches!(next, '-' | '_' | '.')))
    })
}

impl Walker {
    /// The skills whose directory a hook command, or a script it runs inside
    /// `base`, names. `expand` turns the variables a command may use into paths.
    pub(super) fn hook_skills(
        &mut self,
        commands: &[String],
        expand: &dyn Fn(&str) -> String,
        base: &Utf8Path,
        skills: &[(SourceId, Utf8PathBuf)],
    ) {
        let roots = [fs::canonicalize(base).unwrap_or_else(|_| base.to_owned())];
        for command in commands {
            let command = expand(command);
            let mut text = command.clone();
            for token in command.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'')) {
                let script = Utf8Path::new(token);
                if script.is_absolute()
                    && script.starts_with(base)
                    && is_plain_script(script)
                    && let Some(body) = Self::read_within(script, &roots, MAX_SCRIPT_BYTES)
                {
                    text.push('\n');
                    text.push_str(&expand(&body));
                }
            }
            for (id, dir) in skills {
                if names_dir(&text, dir.as_str()) {
                    self.scan.hook_injected.insert(id.clone());
                }
            }
        }
    }

    /// The `SessionStart` commands a plugin declares: `hooks/hooks.json`, or
    /// the manifest's `hooks`, inline or as paths inside the plugin.
    pub(super) fn plugin_hook_commands(
        &mut self,
        plugin: &Utf8Path,
        root: &Utf8Path,
        manifest: Option<&Value>,
    ) -> Vec<String> {
        let mut documents = Vec::new();
        let mut files = vec![plugin.join("hooks/hooks.json")];
        match manifest.and_then(|m| m.get("hooks")) {
            Some(Value::Object(map)) => documents.push(Value::Object(map.clone())),
            Some(Value::String(path)) => files.push(plugin.join(path)),
            Some(Value::Array(paths)) => {
                files.extend(
                    paths
                        .iter()
                        .filter_map(Value::as_str)
                        .map(|p| plugin.join(p)),
                );
            }
            _ => {}
        }
        for file in files {
            let inside = matches!(fs::canonicalize(&file), Ok(real) if real.starts_with(root));
            if inside && let Some(text) = self.read(&file, file.as_str()) {
                documents.extend(serde_json::from_str(&text).ok());
            }
        }
        documents.iter().flat_map(session_start_commands).collect()
    }

    /// Link the hooks of the hall's and the user's settings to the skills
    /// scanned so far.
    pub(super) fn settings_hooks(&mut self, hall: &Utf8Path, home: &Utf8Path) {
        let skills: Vec<(SourceId, Utf8PathBuf)> = self
            .scan
            .items
            .iter()
            .filter_map(|item| {
                let path = item.path.as_ref()?;
                (path.file_name() == Some("SKILL.md"))
                    .then(|| Some((item.source.id.clone(), path.parent()?.to_owned())))?
            })
            .collect();
        let files = [".claude/settings.json", ".claude/settings.local.json"];
        for base in [home, hall] {
            // The settings are read quietly and only from inside `base`: the
            // store is never among the roots.
            let roots = [fs::canonicalize(base).unwrap_or_else(|_| base.to_owned())];
            let mut commands = Vec::new();
            for file in files {
                let text = Self::read_within(&base.join(file), &roots, MAX_SETTINGS_BYTES);
                if let Some(document) = text.and_then(|t| serde_json::from_str(&t).ok()) {
                    commands.extend(session_start_commands(&document));
                }
            }
            let expand = |text: &str| {
                text.replace("${CLAUDE_PROJECT_DIR}", hall.as_str())
                    .replace("$CLAUDE_PROJECT_DIR", hall.as_str())
                    .replace("${HOME}", home.as_str())
                    .replace("$HOME", home.as_str())
                    .replace("~/", &format!("{home}/"))
            };
            self.hook_skills(&commands, &expand, base, &skills);
        }
    }
}
