//! Which plugins the harness loads. A marketplace clone holds every plugin on
//! offer, so only two records count: installs that settings enable, and the
//! plugins synced from the account.

use std::collections::{HashMap, HashSet};

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::Value;

use super::{Walker, Why, logical};
use crate::domain::context::{Owner, Scope, SourceClass, SourceId};
use crate::infra::fs;

impl Walker {
    pub(super) fn plugin_roots(
        &mut self,
        hall: &Utf8Path,
        home: &Utf8Path,
    ) -> Vec<(Utf8PathBuf, String)> {
        let enabled = self.enabled_plugins(hall, home);
        let mut roots = self.installed(home, &enabled);
        roots.extend(self.synced(home, &enabled));
        roots.sort();
        roots.dedup_by(|a, b| a.0 == b.0);
        roots
    }

    pub(super) fn plugin_skills(&mut self, plugin: &Utf8Path, home: &Utf8Path, name: &str) {
        let Ok(root) = fs::canonicalize(plugin) else {
            return;
        };
        if !self.roots.iter().any(|allowed| root.starts_with(allowed)) {
            self.exclude(plugin.as_str(), Why::OutsideRoots);
            return;
        }

        let manifest_path = plugin.join(".claude-plugin/plugin.json");
        let manifest = match fs::canonicalize(&manifest_path) {
            Ok(path) if path.starts_with(&root) => self.json(&path),
            Ok(_) => {
                self.exclude(manifest_path.as_str(), Why::OutsideRoots);
                None
            }
            Err(_) => None,
        };
        let name = manifest
            .as_ref()
            .and_then(|m| m.get("name"))
            .and_then(Value::as_str)
            .unwrap_or(name);
        let mut pending = vec![(plugin.join("skills"), false)];
        pending.extend(
            Self::declared_skills(plugin, &root, manifest.as_ref())
                .into_iter()
                .map(|path| {
                    let is_skill = path.file_name() == Some("SKILL.md");
                    (path, is_skill)
                }),
        );
        pending.reverse();
        let mut visited = HashSet::new();
        let mut found = Vec::new();
        while let Some((path, is_skill)) = pending.pop() {
            let Ok(real) = fs::canonicalize(&path) else {
                if is_skill && !matches!(fs::exists(&path), Ok(false)) {
                    self.exclude(path.as_str(), Why::Unreadable);
                }
                continue;
            };
            if !is_skill && !matches!(fs::is_dir(&real), Ok(true)) {
                continue;
            }
            if !real.starts_with(&root) {
                self.exclude(path.as_str(), Why::OutsideRoots);
                continue;
            }
            if is_skill {
                let shown = format!("~/{}", logical(home, &path));
                if let Some(text) = self.read_skill(&real, &shown, &Scope::User) {
                    if let Some(skill) = path.parent().and_then(Utf8Path::file_name) {
                        let id = SourceId::new(SourceClass::External, &shown);
                        found.push((id.clone(), path.parent().unwrap_or(&path).to_owned()));
                        self.scan
                            .plugin_skills
                            .insert(id, format!("{name}:{skill}"));
                    }
                    self.record_skill(
                        &path,
                        &shown,
                        &Scope::User,
                        SourceClass::External,
                        Owner::Vendor,
                        &text,
                    );
                }
                continue;
            }
            if !visited.insert(real.clone()) {
                continue;
            }
            let Ok(entries) = fs::read_dir(&real) else {
                self.exclude(path.as_str(), Why::Unreadable);
                continue;
            };
            pending.extend(entries.iter().rev().filter_map(|entry| {
                let name = entry.file_name()?;
                Some((path.join(name), name == "SKILL.md"))
            }));
        }
        let commands = self.plugin_hook_commands(plugin, &root, manifest.as_ref());
        let expand = |text: &str| {
            text.replace("${CLAUDE_PLUGIN_ROOT}", plugin.as_str())
                .replace("$CLAUDE_PLUGIN_ROOT", plugin.as_str())
        };
        self.hook_skills(&commands, &expand, plugin, &found);
    }

    fn declared_skills(
        plugin: &Utf8Path,
        root: &Utf8Path,
        manifest: Option<&Value>,
    ) -> Vec<Utf8PathBuf> {
        let Some(manifest) = manifest else {
            return Vec::new();
        };
        let paths = match manifest.get("skills") {
            Some(Value::String(path)) => vec![path.as_str()],
            Some(Value::Array(paths)) => {
                let Some(paths) = paths.iter().map(Value::as_str).collect::<Option<Vec<_>>>()
                else {
                    return Vec::new();
                };
                paths
            }
            _ => return Vec::new(),
        };
        paths
            .into_iter()
            .filter(|path| !path.is_empty())
            .map(Utf8Path::new)
            .filter(|path| path.is_relative())
            .map(|path| plugin.join(path.strip_prefix(".").unwrap_or(path)))
            .filter(|path| matches!(fs::canonicalize(path), Ok(real) if real.starts_with(root)))
            .collect()
    }

    fn json(&mut self, path: &Utf8Path) -> Option<Value> {
        let text = self.read(path, path.as_str())?;
        serde_json::from_str(&text).ok()
    }

    fn enabled_plugins(&mut self, hall: &Utf8Path, home: &Utf8Path) -> HashMap<String, Value> {
        // Lowest precedence first, so a later file overrides an earlier one.
        let mut enabled = HashMap::new();
        for path in [
            home.join(".claude/settings.json"),
            hall.join(".claude/settings.json"),
            hall.join(".claude/settings.local.json"),
        ] {
            // The hall's settings are not user files: read them without the
            // store, which `walk` added as the last root.
            let store = path.starts_with(hall).then(|| self.roots.pop()).flatten();
            let settings = self.json(&path);
            self.roots.extend(store);
            if let Some(settings) = settings
                && let Some(map) = settings.get("enabledPlugins").and_then(Value::as_object)
            {
                enabled.extend(map.iter().map(|(id, value)| (id.clone(), value.clone())));
            }
        }
        enabled
    }

    /// `installed_plugins.json` entries whose id `enabledPlugins` turns on.
    fn installed(
        &mut self,
        home: &Utf8Path,
        enabled: &HashMap<String, Value>,
    ) -> Vec<(Utf8PathBuf, String)> {
        let Some(record) = self.json(&home.join(".claude/plugins/installed_plugins.json")) else {
            return Vec::new();
        };
        let Some(plugins) = record.get("plugins").and_then(Value::as_object) else {
            return Vec::new();
        };
        plugins
            .iter()
            .filter(|(id, _)| enabled.get(*id) == Some(&Value::Bool(true)))
            .flat_map(|(id, installs)| {
                let name = id.split_once('@').map_or(id.as_str(), |(name, _)| name);
                installs
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(move |install| {
                        let path = install.get("installPath")?.as_str()?;
                        Some((Utf8PathBuf::from(path), name.to_owned()))
                    })
            })
            .collect()
    }

    /// The current generation of each plugin a sync manifest lists.
    fn synced(
        &mut self,
        home: &Utf8Path,
        enabled: &HashMap<String, Value>,
    ) -> Vec<(Utf8PathBuf, String)> {
        let Ok(buckets) = fs::read_dir(&home.join(".claude/plugins/synced")) else {
            return Vec::new();
        };
        let mut roots = Vec::new();
        for bucket in buckets {
            // The sync keeps marker files beside the account directories.
            if !matches!(fs::is_dir(&bucket), Ok(true)) {
                continue;
            }
            let Some(manifest) = self.json(&bucket.join("manifest.json")) else {
                continue;
            };
            let plugins = manifest.get("plugins").and_then(Value::as_array);
            for plugin in plugins.into_iter().flatten() {
                let Some(name) = plugin.get("name").and_then(Value::as_str) else {
                    continue;
                };
                if enabled.get(&format!("{name}@synced")) == Some(&Value::Bool(false)) {
                    continue;
                }
                let generation = plugin.get("generation").and_then(Value::as_u64);
                let versioned = generation.map(|g| bucket.join(format!("{name}~g{g}")));
                let path = match versioned {
                    Some(dir) if matches!(fs::is_dir(&dir), Ok(true)) => dir,
                    _ => bucket.join(name),
                };
                roots.push((path, name.to_owned()));
            }
        }
        roots
    }
}
