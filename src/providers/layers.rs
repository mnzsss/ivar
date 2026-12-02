//! Config layers a provider loads from dirs between its cwd and the hall root.
//!
//! A shell write the guard never sees can plant one in the feature dir or the
//! sessions dir, so a launch looks for them first
//! ([`Provider::layered_config_files`]).

use camino::{Utf8Path, Utf8PathBuf};

use crate::domain::provider::Provider;

/// Whether `names`, a path's components, match `pattern` (the syntax of
/// [`Provider::layered_config_files`]), compared without case: on a
/// case-insensitive volume `.Codex/Config.toml` is the same file. Unanchored,
/// the pattern may match anywhere in the path as long as it ends the path, or,
/// for a `/**` pattern, has at least one component after it; anchored, it must
/// start at `names[0]` too.
#[must_use]
pub(crate) fn layer_pattern_matches(pattern: &str, names: &[&str], anchored: bool) -> bool {
    let (dirs, beneath) = match pattern.strip_suffix("/**") {
        Some(dirs) => (dirs, true),
        None => (pattern, false),
    };
    let parts: Vec<&str> = dirs.split('/').collect();
    let part_matches = |part: &str, name: &str| match part.strip_suffix('*') {
        Some(prefix) => name
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix)),
        None => part.eq_ignore_ascii_case(name),
    };
    let fits = |start: usize| {
        let end = start + parts.len();
        let Some(window) = names.get(start..end) else {
            return false;
        };
        (if beneath {
            end < names.len()
        } else {
            end == names.len()
        }) && parts
            .iter()
            .zip(window)
            .all(|(part, name)| part_matches(part, name))
    };
    if anchored {
        fits(0)
    } else if beneath {
        (0..names.len()).any(fits)
    } else {
        names.len() >= parts.len() && fits(names.len() - parts.len())
    }
}

/// Every layered config file or dir of `provider` in a dir from `cwd` up to,
/// not including, the hall root. A `/**` pattern counts when its dir holds an
/// entry. Names are compared without case, as [`layer_pattern_matches`] does:
/// on a case-insensitive volume `.OpenCode/Plugins/x.ts` is loaded too.
/// Patterns with a `*` component are not looked for: no layered pattern has
/// one (a unit test and a debug assertion hold that).
pub(crate) fn stray_layers(
    provider: Provider,
    hall_root: &Utf8Path,
    cwd: &Utf8Path,
) -> Vec<Utf8PathBuf> {
    cwd.ancestors()
        .take_while(|dir| *dir != hall_root && dir.starts_with(hall_root))
        .flat_map(|dir| {
            provider
                .layered_config_files()
                .iter()
                .filter_map(move |pattern| {
                    debug_assert!(
                        !pattern.trim_end_matches("/**").contains('*'),
                        "layered pattern `{pattern}` has a `*` component"
                    );
                    let (layer, is_dir) = match pattern.strip_suffix("/**") {
                        Some(layer_dir) => (layer_dir, true),
                        None => (*pattern, false),
                    };
                    let found = find_ignoring_case(dir, layer)?;
                    let present = if is_dir {
                        std::fs::read_dir(&found).is_ok_and(|mut entries| entries.next().is_some())
                    } else {
                        true
                    };
                    present.then_some(found)
                })
        })
        .collect()
}

/// The path `relative` (`/`-separated) names under `dir`, resolving each
/// component against the dir's entries without case. `None` when absent.
fn find_ignoring_case(dir: &Utf8Path, relative: &str) -> Option<Utf8PathBuf> {
    let mut path = dir.to_path_buf();
    for part in relative.split('/') {
        let exact = path.join(part);
        path = if exact.symlink_metadata().is_ok() {
            exact
        } else {
            std::fs::read_dir(&path)
                .ok()?
                .filter_map(Result::ok)
                .find(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .eq_ignore_ascii_case(part)
                })
                .and_then(|entry| Utf8PathBuf::from_path_buf(entry.path()).ok())?
        };
    }
    Some(path)
}

#[cfg(test)]
#[path = "../../tests/unit/providers/layers.rs"]
mod tests;
