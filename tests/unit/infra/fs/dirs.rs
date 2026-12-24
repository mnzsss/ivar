//! Where ivar keeps its data and its cache.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use rstest::rstest;

use super::*;

// -- data_dir: tested through the pure `data_dir_from` cascade so nothing
// here touches the process environment (which races across concurrently-run
// tests — see `github::token_from` for the same pattern).

#[rstest]
#[case::uses_xdg_data_home_when_absolute(
    Some("/custom/data"),
    Some("/home/someone"),
    None,
    None,
    "linux",
    "/custom/data"
)]
#[case::falls_through_when_xdg_data_home_is_relative(
    Some("relative/data"),
    Some("/home/someone"),
    None,
    None,
    "linux",
    "/home/someone/.local/share"
)]
#[case::falls_through_when_xdg_data_home_is_empty(
    Some(""),
    Some("/home/someone"),
    None,
    None,
    "linux",
    "/home/someone/.local/share"
)]
#[case::uses_home_when_xdg_data_home_is_unset(
    None,
    Some("/home/someone"),
    None,
    None,
    "linux",
    "/home/someone/.local/share"
)]
#[case::macos_uses_xdg_when_absolute(
    Some("/custom/data"),
    Some("/Users/someone"),
    Some("/Users/someone/AppData/Roaming"),
    None,
    "macos",
    "/custom/data"
)]
#[case::macos_falls_through_to_home_library_application_support(
    None,
    Some("/Users/someone"),
    None,
    None,
    "macos",
    "/Users/someone/Library/Application Support"
)]
#[case::macos_falls_through_when_xdg_is_relative(
    Some("relative/data"),
    Some("/Users/someone"),
    None,
    None,
    "macos",
    "/Users/someone/Library/Application Support"
)]
#[case::windows_uses_xdg_when_absolute(
    Some("/custom/data"),
    None,
    Some("/home/someone/AppData/Roaming"),
    Some("/home/someone/AppData/Local"),
    "windows",
    "/custom/data"
)]
#[case::windows_uses_appdata_when_xdg_unset(
    None,
    None,
    Some("/home/someone/AppData/Roaming"),
    Some("/home/someone/AppData/Local"),
    "windows",
    "/home/someone/AppData/Roaming"
)]
#[case::windows_falls_back_to_localappdata(
    None,
    None,
    None,
    Some("/home/someone/AppData/Local"),
    "windows",
    "/home/someone/AppData/Local"
)]
#[case::windows_rejects_relative_appdata(
    None,
    None,
    Some("relative/appdata"),
    Some("/home/someone/AppData/Local"),
    "windows",
    "/home/someone/AppData/Local"
)]
fn data_dir_from_resolves(
    #[case] xdg: Option<&str>,
    #[case] home: Option<&str>,
    #[case] appdata: Option<&str>,
    #[case] local_appdata: Option<&str>,
    #[case] os: &str,
    #[case] expected: &str,
) {
    let resolved = data_dir_from(
        xdg.map(str::to_owned),
        home.map(str::to_owned),
        appdata.map(str::to_owned),
        local_appdata.map(str::to_owned),
        os,
    )
    .unwrap();
    assert_eq!(resolved, Utf8PathBuf::from(expected));
}

#[test]
fn data_dir_from_fails_naming_what_it_looked_for_when_neither_resolves() {
    let failure = data_dir_from(None, None, None, None, "linux").unwrap_err();
    assert_eq!(failure.code, "fs.data_dir");
    assert!(
        failure
            .expected
            .as_deref()
            .unwrap_or("")
            .contains("XDG_DATA_HOME")
    );
    assert!(failure.expected.as_deref().unwrap_or("").contains("HOME"));
}

#[rstest]
#[case::fails_when_xdg_data_home_is_relative_and_home_is_unset(
    Some("relative/data"),
    None,
    None,
    None,
    "linux"
)]
#[case::macos_fails_without_xdg_or_home(None, None, None, None, "macos")]
#[case::windows_rejects_empty_localappdata(None, None, Some(""), None, "windows")]
#[case::windows_fails_without_any_path(None, None, None, None, "windows")]
fn data_dir_from_refuses(
    #[case] xdg: Option<&str>,
    #[case] home: Option<&str>,
    #[case] appdata: Option<&str>,
    #[case] local_appdata: Option<&str>,
    #[case] os: &str,
) {
    let failure = data_dir_from(
        xdg.map(str::to_owned),
        home.map(str::to_owned),
        appdata.map(str::to_owned),
        local_appdata.map(str::to_owned),
        os,
    )
    .unwrap_err();
    assert_eq!(failure.code, "fs.data_dir");
}

// -- cache_dir: the same pure-cascade shape as data_dir ----------------------

#[rstest]
#[case::uses_xdg_cache_home_when_absolute(
    Some("/xdg/cache"),
    Some("/home/u"),
    "linux",
    "/xdg/cache"
)]
#[case::ignores_a_relative_xdg_cache_home(
    Some("relative/cache"),
    Some("/home/u"),
    "linux",
    "/home/u/.cache"
)]
#[case::ignores_an_empty_xdg_cache_home(Some(""), Some("/home/u"), "linux", "/home/u/.cache")]
#[case::uses_library_caches_on_macos(None, Some("/Users/u"), "macos", "/Users/u/Library/Caches")]
fn cache_dir_from_resolves(
    #[case] xdg: Option<&str>,
    #[case] home: Option<&str>,
    #[case] os: &str,
    #[case] expected: &str,
) {
    let resolved = cache_dir_from(xdg.map(str::to_owned), home.map(str::to_owned), os).unwrap();
    assert_eq!(resolved, Utf8PathBuf::from(expected));
}

#[test]
fn cache_dir_from_fails_naming_what_it_looked_for() {
    let failure = cache_dir_from(None, None, "linux").unwrap_err();
    assert!(failure.what.contains("XDG_CACHE_HOME"), "{}", failure.what);
    assert!(failure.what.contains("HOME"), "{}", failure.what);
}
