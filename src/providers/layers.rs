//! Config layers a provider loads from dirs between its cwd and the hall root.
//!
//! A shell write the guard never sees can plant one in the feature dir or the
//! sessions dir, so a launch looks for them first
//! ([`Provider::layered_config_files`]).

use camino::{Utf8Path, Utf8PathBuf};

use crate::domain::provider::Provider;

/// Every layered config file or dir of `provider` in a dir from `cwd` up to,
/// not including, the hall root. A `/**` pattern counts when its dir holds an
/// entry. Patterns with a `*` component are not looked for: no layered
/// pattern has one.
pub(crate) fn stray_layers(
    provider: Provider,
    hall_root: &Utf8Path,
    cwd: &Utf8Path,
) -> Vec<Utf8PathBuf> {
    cwd.ancestors()
        .take_while(|dir| *dir != hall_root && dir.starts_with(hall_root))
        .flat_map(|dir| {
            provider.layered_config_files().iter().map(move |pattern| {
                match pattern.strip_suffix("/**") {
                    Some(layer_dir) => (dir.join(layer_dir), true),
                    None => (dir.join(pattern), false),
                }
            })
        })
        .filter(|(path, is_dir)| {
            if *is_dir {
                std::fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_some())
            } else {
                path.symlink_metadata().is_ok()
            }
        })
        .map(|(path, _)| path)
        .collect()
}
