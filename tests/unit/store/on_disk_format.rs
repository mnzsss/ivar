#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

//! Keeps the "Current versions" table in `docs/reference/on-disk-format-versions.md`
//! equal to the version constants the code stamps on disk.

use std::collections::BTreeMap;

use crate::domain::agent::receipt::RECEIPT_VERSION;
use crate::domain::feature::{CLEANUP_RECORD_SCHEMA_VERSION, Feature, RUN_CURRENT_VERSION};
use crate::domain::name::{BranchName, FeatureName};
use crate::domain::provider::Provider;
use crate::domain::session::SessionState;
use crate::store::feature::remote::RemoteRecord;
use crate::store::{feature, global, manifest, session};

const DOC: &str = include_str!("../../../docs/reference/on-disk-format.md");
const VERSIONS: &str = include_str!("../../../docs/reference/on-disk-format-versions.md");
const DATABASES: &str = include_str!("../../../docs/reference/on-disk-format-databases.md");

#[test]
fn the_contract_page_points_at_its_split_sections() {
    assert!(DOC.contains("](on-disk-format-versions.md)"));
    assert!(DOC.contains("](on-disk-format-databases.md)"));
    assert!(VERSIONS.contains("\n## Current versions\n"));
    assert!(DATABASES.contains("\n## Graph database"));
}

#[test]
fn what_lives_where_names_both_hall_databases_and_their_locks() {
    let layout = crate::store::layout::Layout::at(camino::Utf8PathBuf::from("/hall"));
    for path in [
        layout.graph_db(),
        layout.graph_lock(),
        layout.memory_db(),
        layout.memory_lock(),
    ] {
        let relative = path.strip_prefix("/hall").unwrap();
        assert!(
            DOC.contains(&format!("\n  {relative} ")),
            "on-disk-format.md `What lives where` does not list `{relative}`"
        );
    }
    assert!(DATABASES.contains("\n## Graph database (`.ivar/graph.db`)\n"));
    assert!(DATABASES.contains("\n## Memory database (`.ivar/memory.db`)\n"));
    assert!(!DATABASES.contains("SQLite at `.ivar/memory.db`"));
}

/// The rows of the "Current versions" table, keyed by the file cell's text
/// with its backticks removed.
fn documented_versions() -> BTreeMap<String, u32> {
    let section = VERSIONS
        .split("\n## Current versions\n")
        .nth(1)
        .expect("doc has a `## Current versions` section");
    let section = section.split("\n#").next().unwrap();

    section
        .lines()
        .filter(|line| line.starts_with('|'))
        .skip(2) // header and separator rows
        .map(|line| {
            let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
            assert_eq!(cells.len(), 2, "malformed table row: {line}");
            let version = cells[1]
                .parse()
                .unwrap_or_else(|_| panic!("version is not a number: {line}"));
            (cells[0].replace('`', ""), version)
        })
        .collect()
}

#[test]
fn current_versions_table_matches_the_code() {
    let feature_name = FeatureName::new("checkout").unwrap();
    let branch = BranchName::new("checkout").unwrap();
    let domain_feature = Feature::new(feature_name, branch).version();
    let domain_session = SessionState::new(Provider::ClaudeCode, "2026-01-01T00:00:00Z").version();

    // The domain type and the store each own a copy of the number; both
    // must agree with each other as well as with the doc.
    assert_eq!(domain_feature, feature::CURRENT_VERSION);
    assert_eq!(domain_session, session::CURRENT_VERSION);

    let expected: BTreeMap<String, u32> = [
        ("ivar.json", manifest::CURRENT_VERSION),
        (
            ".ivar/features/<feature>/feature.json",
            feature::CURRENT_VERSION,
        ),
        (
            ".ivar/features/<feature>/execution/run.json",
            RUN_CURRENT_VERSION,
        ),
        (
            ".ivar/features/<feature>/remote.json",
            RemoteRecord::default().version,
        ),
        ("<view dir>/state.json", session::CURRENT_VERSION),
        (".ivar/agents/runs/<agent>/<run-id>.json", RECEIPT_VERSION),
        ("cleanup record", CLEANUP_RECORD_SCHEMA_VERSION),
        (
            "~/.ivar/global/settings/config.json",
            crate::domain::global::CONFIG_VERSION,
        ),
    ]
    .into_iter()
    .map(|(file, version)| (file.to_owned(), version))
    .collect();

    assert_eq!(
        documented_versions(),
        expected,
        "docs/reference/on-disk-format-versions.md `Current versions` table drifted from the code"
    );
}

#[test]
fn the_global_page_shows_the_files_as_the_code_writes_them() {
    use std::collections::BTreeSet;

    use crate::domain::global::GlobalConfig;
    use crate::domain::skill::ExternalRef;
    use crate::store::layout::GlobalLayout;

    const GLOBAL: &str = include_str!("../../../docs/reference/on-disk-format-global.md");
    let (_guard, home) = crate::test_support::canonical_temp_dir();
    let layout = GlobalLayout::at(&home);
    global::write_config(
        &layout,
        &GlobalConfig::new(
            BTreeSet::from([Provider::ClaudeCode, Provider::Codex]),
            BTreeSet::from(["rust-review".to_owned()]),
        ),
    )
    .unwrap();
    let config = crate::infra::fs::read_text(&layout.config())
        .unwrap()
        .unwrap();
    assert!(GLOBAL.contains(&format!("```json\n{config}```")));

    let pointer = global::pointer(
        "rust-review",
        &ExternalRef {
            repo: "acme/skills".into(),
            path: "skills/rust-review".into(),
            git_ref: "HEAD".into(),
            sha: Some("0123456789abcdef0123456789abcdef01234567".into()),
            categories: Vec::new(),
        },
    )
    .unwrap();
    assert!(GLOBAL.contains(&format!("```text\n{pointer}```")));
}

#[test]
fn the_snapshot_ref_and_its_local_record_are_documented() {
    assert!(
        DOC.contains("\n  .ivar/features/<f>/remote.json "),
        "on-disk-format.md `What lives where` does not list `remote.json`"
    );
    assert!(DOC.contains("\n## Feature snapshots\n"));
    assert!(DOC.contains("`refs/ivar/features/<feature>`"));
}

#[test]
fn layout_lists_no_hall_level_state_file() {
    assert!(
        !DOC.contains(".ivar/state.json")
            && !VERSIONS.contains(".ivar/state.json")
            && !DATABASES.contains(".ivar/state.json"),
        "no hall-level `.ivar/state.json` exists; session state lives in each View Dir"
    );
}

#[test]
fn memory_schema_version_in_the_docs_matches_the_code() {
    use crate::store::memory::schema::MEMORY_SCHEMA_VERSION;
    const DATABASES: &str = include_str!("../../../docs/reference/on-disk-format-databases.md");
    assert!(
        DATABASES.contains(&format!("| Current schema | {MEMORY_SCHEMA_VERSION} ")),
        "on-disk-format-databases.md `Current schema` drifted from MEMORY_SCHEMA_VERSION"
    );
    assert!(
        VERSIONS.contains(&format!("{MEMORY_SCHEMA_VERSION} today")),
        "on-disk-format-versions.md memory schema sentence drifted from MEMORY_SCHEMA_VERSION"
    );
}

#[test]
fn graph_schema_version_in_the_docs_matches_the_code() {
    use crate::store::graph::schema::SCHEMA_VERSION;
    const DATABASES: &str = include_str!("../../../docs/reference/on-disk-format-databases.md");
    assert!(
        DATABASES.contains(&format!("### Graph schema v{SCHEMA_VERSION}")),
        "on-disk-format-databases.md has no section for graph schema v{SCHEMA_VERSION}"
    );
    assert!(
        DATABASES.contains("page_anchors")
            && DATABASES.contains("memory_usage")
            && DATABASES.contains("memory_misses")
    );
}

#[test]
fn the_page_format_doc_exists_is_linked_and_names_the_roots() {
    const PAGES: &str = include_str!("../../../docs/reference/on-disk-format-pages.md");
    assert!(DOC.contains("](on-disk-format-pages.md)"));
    for needle in [
        "docs/memory/<kind>/",
        ".ivar/memory/<kind>/",
        "relations",
        "YYYY-MM-DDTHH:MM:SSZ",
    ] {
        assert!(
            PAGES.contains(needle),
            "on-disk-format-pages.md must mention `{needle}`"
        );
    }
}

#[test]
fn the_pages_adr_and_readme_describe_the_new_layout() {
    const ADR: &str = include_str!("../../../docs/adr/0010-pages-in-hall-docs.md");
    const README: &str = include_str!("../../../README.md");
    assert!(ADR.contains("docs/memory"));
    assert!(README.contains("ivar memory query"));
}
