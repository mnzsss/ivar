//! Unit tests for migrating the oldest `ivar.json` versions (v1 to v4) in
//! `crate::store::manifest::persistence`.
//!
//! Split from `persistence.rs` to stay under the file size limit.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::tests::sample_manifest;
use super::*;
use crate::infra::{fs, json};
use crate::test_support::utf8_temp_dir;

// -- v1 -> v3 committed migration, through v2 --------------------------------

/// The exact v1 shape ivar wrote before the v2 bump: no `integration` at the
/// top level, no `checks` on any repo.
fn v1_manifest_bytes() -> &'static str {
    r#"{"version":1,"name":"acme","providers":{"available":["claude-code","opencode"],"default":"claude-code"},"repos":[{"name":"api","url":"git@github.com:acme/api.git","default_branch":"main"},{"name":"web","url":"git@github.com:acme/web.git","default_branch":"main"}]}"#
}

/// The exact v2 shape ivar wrote before the v3 bump: `integration` and
/// `checks` present (v1 → v2's own additions), no server carries `oauth`
/// (v3's addition, which v2 could not have had).
fn v2_manifest_bytes() -> &'static str {
    r#"{"version":2,"name":"acme","integration":{"strategy":"squash","via":"local"},"providers":{"available":["claude-code","opencode"],"default":"claude-code"},"repos":[{"name":"api","url":"git@github.com:acme/api.git","default_branch":"main","checks":[]}]}"#
}

/// A v3 file as ivar wrote them when `sse` was still accepted. The transport
/// vocabulary closed to `http`/`local` after v3, so this shape is exactly
/// what a user upgrading across that break has on disk.
fn v3_manifest_bytes() -> &'static str {
    r#"{"version":3,"name":"acme","integration":{"strategy":"squash","via":"local"},"providers":{"available":["claude-code","opencode"],"default":"claude-code"},"repos":[{"name":"api","url":"git@github.com:acme/api.git","default_branch":"main","checks":[]}],"mcp":[{"name":"figma","type":"sse","url":"https://mcp.figma.com/mcp","oauth":{"client_id":"client-123","client_secret_env":"IVAR_MCP_ACME_FIGMA_SECRET"}}]}"#
}

/// The same v3 shape with the transport already migrated by hand: `oauth`
/// present with `client_id` and `client_secret_env` but no `token_url` or
/// `resource` (v4's additions, which a v3 file could not have had).
fn v3_canonical_manifest_bytes() -> &'static str {
    r#"{"version":3,"name":"acme","integration":{"strategy":"squash","via":"local"},"providers":{"available":["claude-code","opencode"],"default":"claude-code"},"repos":[{"name":"api","url":"git@github.com:acme/api.git","default_branch":"main","checks":[]}],"mcp":[{"name":"figma","type":"http","url":"https://mcp.figma.com/mcp","oauth":{"client_id":"client-123","client_secret_env":"IVAR_MCP_ACME_FIGMA_SECRET"}}]}"#
}

#[test]
fn a_v1_manifest_reads_in_memory_as_current_without_rewriting_the_file() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let original = v1_manifest_bytes();
    fs::write_text(&layout.manifest(), original).unwrap();

    let manifest = Manifest::read(&layout).unwrap().unwrap();

    assert_eq!(manifest.version(), 8);
    assert_eq!(
        manifest.integration(),
        crate::domain::feature::IntegrationPolicy::default()
    );
    assert_eq!(manifest.repos().len(), 2);
    for repo in manifest.repos() {
        assert!(repo.checks().is_empty());
    }
    assert!(manifest.mcp_servers().is_empty());

    let bytes_after = fs::read_bytes(&layout.manifest()).unwrap().unwrap();
    assert_eq!(
        bytes_after,
        original.as_bytes(),
        "a committed read must never rewrite the file"
    );
}

#[test]
fn a_v2_manifest_reads_in_memory_as_current_without_rewriting_the_file() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let original = v2_manifest_bytes();
    fs::write_text(&layout.manifest(), original).unwrap();

    let manifest = Manifest::read(&layout).unwrap().unwrap();

    assert_eq!(manifest.version(), 8);
    assert_eq!(manifest.repos().len(), 1);
    assert!(manifest.mcp_servers().is_empty());

    let bytes_after = fs::read_bytes(&layout.manifest()).unwrap().unwrap();
    assert_eq!(
        bytes_after,
        original.as_bytes(),
        "a committed read must never rewrite the file"
    );
}

#[test]
fn migration_plan_available_for_v1_and_v2_and_unreachable_for_v0() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);

    fs::write_text(&layout.manifest(), v1_manifest_bytes()).unwrap();
    let plan = Manifest::plan(&layout).unwrap().unwrap();
    assert_eq!(plan, MigrationPlan::Available { from: 1, to: 8 });

    fs::write_text(&layout.manifest(), v2_manifest_bytes()).unwrap();
    let plan = Manifest::plan(&layout).unwrap().unwrap();
    assert_eq!(plan, MigrationPlan::Available { from: 2, to: 8 });

    fs::write_text(
        &layout.manifest(),
        r#"{"name":"acme","providers":{"available":["claude-code"],"default":"claude-code"},"repos":[]}"#,
    )
    .unwrap();
    let plan = Manifest::plan(&layout).unwrap().unwrap();
    assert_eq!(plan, MigrationPlan::Unreachable { from: 0, to: 8 });
}

/// A canonical v5 file as 0.24 writes it: a hall with an MCP server and a
/// context section that predate profiles.

#[test]
fn a_plain_write_refuses_a_v1_file_and_explicit_migrate_writes_canonical_current() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let original = v1_manifest_bytes();
    fs::write_text(&layout.manifest(), original).unwrap();

    // A plain write refuses while the on-disk file is older than current.
    let error = Manifest::write(&layout, &sample_manifest()).unwrap_err();
    assert!(matches!(
        error,
        Error::Store(versioned::Error::CommittedRefusesImplicitUpgrade { .. })
    ));

    // The explicit migrate advances the committed file to canonical v5,
    // stepping through v2, v3, and v4 on the way.
    let migrated = Manifest::migrate(&layout).unwrap().unwrap();
    assert_eq!(migrated.version(), 8);
    assert_eq!(migrated.repos().len(), 2);

    let on_disk = fs::read_text(&layout.manifest()).unwrap().unwrap();
    let expected = json::to_canonical_string(&serde_json::json!({
        "version": 8,
        "name": "acme",
        "$schema": "https://ivar.run/schema/8.json",
        "integration": { "strategy": "squash", "via": "local" },
        "providers": { "available": ["claude-code", "opencode"], "default": "claude-code" },
        "repos": [
            { "name": "api", "url": "git@github.com:acme/api.git", "default_branch": "main" },
            { "name": "web", "url": "git@github.com:acme/web.git", "default_branch": "main" }
        ],
    }))
    .unwrap();
    assert_eq!(on_disk, expected);
}

#[test]
fn a_plain_write_refuses_a_v2_file_and_explicit_migrate_writes_canonical_current() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let original = v2_manifest_bytes();
    fs::write_text(&layout.manifest(), original).unwrap();

    let error = Manifest::write(&layout, &sample_manifest()).unwrap_err();
    assert!(matches!(
        error,
        Error::Store(versioned::Error::CommittedRefusesImplicitUpgrade { .. })
    ));

    // v2 -> v3 adds nothing to the data — the migration exists purely to
    // advance the stamped version, and this hall's own repo (with no `mcp`
    // array at all) proves that round-trips exactly as it did before.
    let migrated = Manifest::migrate(&layout).unwrap().unwrap();
    assert_eq!(migrated.version(), 8);
    assert!(migrated.mcp_servers().is_empty());

    let on_disk = fs::read_text(&layout.manifest()).unwrap().unwrap();
    let expected = json::to_canonical_string(&serde_json::json!({
        "version": 8,
        "name": "acme",
        "$schema": "https://ivar.run/schema/8.json",
        "integration": { "strategy": "squash", "via": "local" },
        "providers": { "available": ["claude-code", "opencode"], "default": "claude-code" },
        "repos": [
            { "name": "api", "url": "git@github.com:acme/api.git", "default_branch": "main" }
        ],
    }))
    .unwrap();
    assert_eq!(on_disk, expected);
}

/// `C-BREAKING-CHANGE`: `sse` is not a deprecated alias, so a v3 file that
/// used it cannot migrate silently — the transport is a manual edit. The
/// refusal must name the entry and the canonical replacement rather than
/// failing as a generic parse error.
#[test]
fn a_v3_manifest_using_a_retired_transport_refuses_to_migrate_and_names_the_replacement() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    fs::write_text(&layout.manifest(), v3_manifest_bytes()).unwrap();

    let error = Manifest::migrate(&layout).unwrap_err();
    match &error {
        Error::InvalidMcpType { name, transport } => {
            assert_eq!(name, "figma");
            assert_eq!(transport, "sse");
        }
        other => panic!("expected InvalidMcpType, got: {other:?}"),
    }

    let failure = crate::error::Failure::from(error);
    assert!(
        failure
            .fix_actions
            .iter()
            .any(|action| action.what.contains("`http`")),
        "the fix must name the canonical replacement: {failure:?}"
    );

    // The file is left exactly as it was: a refused migration never rewrites.
    let on_disk = fs::read_text(&layout.manifest()).unwrap().unwrap();
    assert_eq!(on_disk, v3_manifest_bytes());
}

/// A v3 file whose MCP entries already use the canonical vocabulary migrates
/// to v5 with its `oauth` fields intact, and without fabricating a
/// `token_url` or `resource` that the v3 file never carried.
#[test]
fn a_v3_manifest_with_oauth_migrates_to_v5_with_fields_intact_and_no_fabricated_token_url() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let original = v3_canonical_manifest_bytes();
    fs::write_text(&layout.manifest(), original).unwrap();

    let error = Manifest::write(&layout, &sample_manifest()).unwrap_err();
    assert!(matches!(
        error,
        Error::Store(versioned::Error::CommittedRefusesImplicitUpgrade { .. })
    ));

    let migrated = Manifest::migrate(&layout).unwrap().unwrap();
    assert_eq!(migrated.version(), 8);
    let servers = migrated.mcp_servers();
    assert_eq!(servers.len(), 1);
    let server = &servers[0];
    assert_eq!(server.name, "figma");
    let oauth = server.oauth.as_ref().expect("oauth must remain present");
    assert_eq!(oauth.client_id, "client-123");
    assert_eq!(
        oauth.client_secret_env.as_deref(),
        Some("IVAR_MCP_ACME_FIGMA_SECRET")
    );
    assert_eq!(oauth.token_url, None);
    assert_eq!(oauth.resource, None);

    let on_disk = fs::read_text(&layout.manifest()).unwrap().unwrap();
    let expected = json::to_canonical_string(&serde_json::json!({
        "version": 8,
        "name": "acme",
        "$schema": "https://ivar.run/schema/8.json",
        "integration": { "strategy": "squash", "via": "local" },
        "providers": { "available": ["claude-code", "opencode"], "default": "claude-code" },
        "repos": [
            { "name": "api", "url": "git@github.com:acme/api.git", "default_branch": "main" }
        ],
        "mcp": [
            {
                "name": "figma",
                "type": "http",
                "url": "https://mcp.figma.com/mcp",
                "oauth": {
                    "client_id": "client-123",
                    "client_secret_env": "IVAR_MCP_ACME_FIGMA_SECRET"
                }
            }
        ]
    }))
    .unwrap();
    assert_eq!(on_disk, expected);
}

#[test]
fn migration_plan_reports_available_from_v3_to_v5() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);

    fs::write_text(&layout.manifest(), v3_manifest_bytes()).unwrap();
    let plan = Manifest::plan(&layout).unwrap().unwrap();
    assert_eq!(plan, MigrationPlan::Available { from: 3, to: 8 });
}
