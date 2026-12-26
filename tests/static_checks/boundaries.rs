//! The crate's boundaries that are not import edges: action reaches provider
//! code only through the `providers` facade, pure modules never read the
//! clock, and network calls stay in named files.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;

use crate::architecture::{display_path, rust_files};

/// Action files that reached a concrete provider module before this check
/// covered every provider, with how many lines do. A ratchet: the count may
/// only fall, and a file not listed may not start. Route new provider-native
/// calls through a function in `src/providers/mod.rs` instead.
const CONCRETE_PROVIDER_DEBT: &[(&str, usize)] = &[
    ("src/action/hall/doctor/harness.rs", 7),
    ("src/action/session/connect.rs", 1),
    ("src/action/session/launch.rs", 2),
    ("src/action/session/start.rs", 2),
    ("src/action/session/start/command.rs", 1),
    ("src/action/session/start/gates.rs", 2),
    ("src/action/session/stop.rs", 1),
    ("tests/unit/action/session/start_base_view.rs", 1),
];

/// Every concrete provider is a directory under `src/providers/`, so a new
/// provider is covered the day it lands instead of when someone remembers.
fn concrete_providers(manifest: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(manifest.join("src/providers"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Lines in `text` that name a concrete provider module: `providers::codex::`,
/// `crate::providers::t3::`, or one inside a `use crate::providers::{…}` group.
fn concrete_provider_lines(text: &str, providers: &[String]) -> usize {
    text.lines()
        .map(str::trim)
        .filter(|line| !(line.starts_with("//") || line.starts_with("/*") || line.starts_with('*')))
        .filter(|line| {
            providers.iter().any(|name| {
                line.contains(&format!("providers::{name}::"))
                    || line.contains(&format!("providers::{name};"))
                    || (line.contains("providers::{")
                        && line
                            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                            .any(|word| word == name))
            })
        })
        .count()
}

#[test]
fn the_concrete_provider_scan_sees_every_spelling() {
    let providers = vec!["codex".to_owned(), "t3".to_owned()];
    let text = "use crate::providers::{self, t3};
                providers::codex::trust::preflight(root)?;
                crate::providers::t3::host::program();
                // providers::codex::trust is fine in a comment
                providers::launch_contract(provider);
";
    assert_eq!(concrete_provider_lines(text, &providers), 3);
}

#[test]
fn action_modules_do_not_import_concrete_providers() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let providers = concrete_providers(manifest);
    assert!(providers.contains(&"codex".to_owned()), "{providers:?}");

    let mut found = Vec::new();
    for dir in ["src/action", "tests/unit/action"] {
        for file in rust_files(&manifest.join(dir)) {
            let count = concrete_provider_lines(&fs::read_to_string(&file).unwrap(), &providers);
            if count > 0 {
                found.push((display_path(manifest, &file), count));
            }
        }
    }
    found.sort();

    let mut problems = Vec::new();
    for (file, count) in &found {
        match CONCRETE_PROVIDER_DEBT.iter().find(|(debt, _)| debt == file) {
            None => problems.push(format!(
                "{file}: {count} new line(s) name a concrete provider"
            )),
            Some((_, allowed)) if count > allowed => problems.push(format!(
                "{file}: {count} lines name a concrete provider, {allowed} allowed"
            )),
            Some((_, allowed)) if count < allowed => problems.push(format!(
                "{file}: down to {count} from {allowed}; lower its CONCRETE_PROVIDER_DEBT entry"
            )),
            Some(_) => {}
        }
    }
    for (debt, _) in CONCRETE_PROVIDER_DEBT {
        if !found.iter().any(|(file, _)| file == debt) {
            problems.push(format!(
                "{debt}: paid off; remove its CONCRETE_PROVIDER_DEBT entry"
            ));
        }
    }
    assert!(
        problems.is_empty(),
        "action modules reach provider-native code only through `src/providers/mod.rs` \
         (concrete providers: {}):\n  {}",
        providers.join(", "),
        problems.join("\n  ")
    );
}

/// Reading the clock makes a function untestable without a clock. `domain` and
/// the TUI widget stay pure; `domain::session` is the one named exception: it
/// stamps a `String` once at construction and never reads it back as a time.
#[test]
fn pure_modules_do_not_read_the_clock() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = rust_files(&manifest.join("src/domain"));
    files.push(manifest.join("src/tui/widget.rs"));
    let mut violations = Vec::new();
    for file in files {
        let shown = display_path(manifest, &file);
        if shown == "src/domain/session.rs" {
            continue;
        }
        for (index, line) in fs::read_to_string(&file).unwrap().lines().enumerate() {
            let code = line.trim_start();
            if !code.starts_with("//")
                && ["SystemTime::now", "Instant::now", "Utc::now", "Local::now"]
                    .iter()
                    .any(|call| code.contains(call))
            {
                violations.push(format!("{shown}:{}", index + 1));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "pure modules read the clock; take the time as an argument instead:\n  {}",
        violations.join("\n  ")
    );
}

/// `ivar` is local-only: every network call is one the user asked for, plus
/// the update check in `src/infra/release.rs`. Each HTTP client use is a named
/// boundary here, and there is no async runtime to hide a background call in.
const NETWORK_BOUNDARIES: &[&str] = &[
    "src/infra/capture_proxy.rs",
    "src/infra/capture_proxy/http.rs",
    "src/infra/capture_proxy/transport.rs",
    "src/infra/figma.rs",
    "src/infra/github.rs",
    "src/infra/mcp_catalog.rs",
    "src/infra/mcp_key.rs",
    "src/infra/mcp_oauth.rs",
    "src/infra/mcp_oauth/fetch.rs",
    "src/infra/mcp_oauth/registration.rs",
    "src/infra/mcp_upstream.rs",
    "src/infra/oauth.rs",
    "src/infra/release.rs",
    "src/infra/webhook.rs",
];

#[test]
fn network_calls_stay_in_named_boundaries() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut users: Vec<String> = rust_files(&manifest.join("src"))
        .into_iter()
        .filter(|file| fs::read_to_string(file).unwrap().contains("ureq::"))
        .map(|file| display_path(manifest, &file))
        .collect();
    users.sort();
    assert_eq!(
        users, NETWORK_BOUNDARIES,
        "a file gained or lost an HTTP client. A new network call needs a user who asked for it; \
         list the file in NETWORK_BOUNDARIES only with that reason in its module doc."
    );

    let cargo = fs::read_to_string(manifest.join("Cargo.toml")).unwrap();
    for runtime in ["tokio", "async-std", "smol", "reqwest"] {
        assert!(
            !cargo
                .lines()
                .any(|line| line.trim_start().starts_with(runtime)),
            "Cargo.toml depends on `{runtime}`: ivar has no async runtime or background network"
        );
    }
}

/// The hall's store is the only place ivar writes an MCP token. A harness's
/// credential store is read, to report a server's state, and never written or
/// logged out of.
#[test]
fn harness_credential_stores_are_read_only() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut violations = Vec::new();
    for file in rust_files(&manifest.join("src/providers")) {
        let shown = display_path(manifest, &file);
        if !shown.ends_with("/auth.rs") {
            continue;
        }
        for (index, line) in fs::read_to_string(&file).unwrap().lines().enumerate() {
            let code = line.trim_start();
            if !code.starts_with("//")
                && ["fs::write", "write_sensitive_atomic", "\"auth-broker\""]
                    .iter()
                    .any(|write| code.contains(write))
            {
                violations.push(format!("{shown}:{}", index + 1));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "a provider's auth module writes into its harness's credential store; a token ivar \
         obtains goes to `store::mcp_tokens`:\n  {}",
        violations.join("\n  ")
    );
}
