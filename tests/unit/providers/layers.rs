#![allow(clippy::unwrap_used)]

use super::*;
use crate::domain::provider::Provider;

#[test]
fn layer_patterns_match_the_end_of_a_path_or_the_start_of_a_view() {
    use super::layer_pattern_matches as matches;
    assert!(matches("opencode.json", &["a", "opencode.json"], false));
    assert!(!matches("opencode.json", &["opencode.json", "a"], false));
    assert!(matches(
        ".opencode/plugin/**",
        &["a", ".opencode", "plugin", "x.ts"],
        false
    ));
    assert!(!matches(
        ".opencode/plugin/**",
        &["a", ".opencode", "plugin"],
        false
    ));
    assert!(matches(".omp/settings*", &[".omp", "settings.json"], true));
    assert!(!matches(
        ".omp/settings*",
        &["a", ".omp", "settings.json"],
        true
    ));
    assert!(!matches(".omp/settings*", &[".omp", "other"], true));
}

// -- Display --------------------------------------------------------------

#[test]
fn no_layered_pattern_has_a_wildcard_component() {
    for provider in Provider::ALL {
        for pattern in provider.layered_config_files() {
            assert!(
                !pattern.trim_end_matches("/**").contains('*'),
                "{provider}: `{pattern}`"
            );
        }
    }
}

#[test]
fn stray_layers_find_entries_whatever_their_case() {
    let (_guard, dir) = crate::test_support::utf8_temp_dir();
    let hall = dir.join("hall");
    let cwd = hall.join("f/s");
    std::fs::create_dir_all(cwd.join("../.OpenCode/Plugins")).unwrap();
    std::fs::write(cwd.join("../.OpenCode/Plugins/x.ts"), "").unwrap();
    std::fs::write(cwd.join("../OpenCode.JSON"), "").unwrap();
    let found = stray_layers(Provider::OpenCode, &hall, &cwd);
    assert_eq!(found.len(), 2, "{found:?}");
}
