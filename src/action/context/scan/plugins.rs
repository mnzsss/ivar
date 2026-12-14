//! Which plugins the harness loads. A marketplace clone holds every plugin on
//! offer, so only two records count: installs that settings enable, and the
//! plugins synced from the account.

use std::collections::HashMap;

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::Value;

use super::Walker;
use crate::infra::fs;

impl Walker {
    pub(super) fn plugin_roots(&mut self, hall: &Utf8Path, home: &Utf8Path) -> Vec<Utf8PathBuf> {
        let mut roots = self.installed(hall, home);
        roots.extend(self.synced(home));
        roots.sort();
        roots.dedup();
        roots
    }

    fn json(&mut self, path: &Utf8Path) -> Option<Value> {
        let text = self.read(path, path.as_str())?;
        serde_json::from_str(&text).ok()
    }

    /// `installed_plugins.json` entries whose id `enabledPlugins` turns on.
    fn installed(&mut self, hall: &Utf8Path, home: &Utf8Path) -> Vec<Utf8PathBuf> {
        let Some(record) = self.json(&home.join(".claude/plugins/installed_plugins.json")) else {
            return Vec::new();
        };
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
                enabled.extend(
                    map.iter()
                        .map(|(id, on)| (id.clone(), on == &Value::Bool(true))),
                );
            }
        }
        let Some(plugins) = record.get("plugins").and_then(Value::as_object) else {
            return Vec::new();
        };
        plugins
            .iter()
            .filter(|(id, _)| enabled.get(*id) == Some(&true))
            .flat_map(|(_, installs)| installs.as_array().into_iter().flatten())
            .filter_map(|install| install.get("installPath").and_then(Value::as_str))
            .map(Utf8PathBuf::from)
            .collect()
    }

    /// The current generation of each plugin a sync manifest lists.
    fn synced(&mut self, home: &Utf8Path) -> Vec<Utf8PathBuf> {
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
                let generation = plugin.get("generation").and_then(Value::as_u64);
                let versioned = generation.map(|g| bucket.join(format!("{name}~g{g}")));
                roots.push(match versioned {
                    Some(dir) if matches!(fs::is_dir(&dir), Ok(true)) => dir,
                    _ => bucket.join(name),
                });
            }
        }
        roots
    }
}
