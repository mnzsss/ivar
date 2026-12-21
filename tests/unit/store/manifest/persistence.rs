//! Unit tests for `crate::store::manifest::persistence`.
//!
//! Physically located here but compiled inside the library crate via `#[path]`
//! so `use super::*` reaches private parent items.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::domain::name::{BranchName, HallName, RepoName};
use crate::domain::provider::Provider;
use crate::infra::{fs, json};
use crate::store::manifest::{Providers, Repo};
use crate::test_support::utf8_temp_dir;

pub(super) fn sample_manifest() -> Manifest {
    Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(
            vec![Provider::ClaudeCode, Provider::OpenCode],
            Provider::ClaudeCode,
        ),
        vec![Repo::new(
            RepoName::new("api").unwrap(),
            "git@github.com:acme/api.git",
            BranchName::new("main").unwrap(),
        )],
    )
    .unwrap()
}

/// A v4 file as written by 0.16: carries the never-consumed `skills` key.
fn v4_manifest_with_skills_bytes() -> &'static str {
    r#"{"$schema":"https://ivar.run/schema/4.json","version":4,"name":"acme","integration":{"strategy":"squash","via":"local"},"providers":{"available":["claude-code","opencode"],"default":"claude-code"},"repos":[],"skills":{"targets":{"claude":true,"opencode":true}}}"#
}

#[test]
fn a_v4_manifest_with_skills_reads_in_memory_without_rewriting_the_file() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    fs::write_text(&layout.manifest(), v4_manifest_with_skills_bytes()).unwrap();

    let manifest = Manifest::read(&layout).unwrap().unwrap();

    assert_eq!(manifest.version(), 8);
    assert_eq!(
        fs::read_text(&layout.manifest()).unwrap().unwrap(),
        v4_manifest_with_skills_bytes()
    );
}

#[test]
fn migrating_a_v4_manifest_drops_the_skills_key() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    fs::write_text(&layout.manifest(), v4_manifest_with_skills_bytes()).unwrap();

    let migrated = Manifest::migrate(&layout).unwrap().unwrap();
    assert_eq!(migrated.version(), 8);

    let on_disk: serde_json::Value =
        serde_json::from_str(&fs::read_text(&layout.manifest()).unwrap().unwrap()).unwrap();
    assert_eq!(on_disk.get("version"), Some(&serde_json::json!(8)));
    assert_eq!(on_disk.get("skills"), None);
    assert_eq!(
        on_disk.get("$schema"),
        Some(&serde_json::json!("https://ivar.run/schema/8.json"))
    );
}

#[test]
fn a_v5_manifest_carrying_skills_is_rejected_as_an_unknown_key() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let v5 = v4_manifest_with_skills_bytes()
        .replace(r#""version":4"#, r#""version":5"#)
        .replace("schema/4.json", "schema/5.json");
    fs::write_text(&layout.manifest(), &v5).unwrap();

    // `skills` is a v7 key again, but the removed `targets` shape stays refused.
    let error = Manifest::read(&layout).unwrap_err();
    assert!(error.to_string().contains("targets"), "{error}");
}

#[test]
fn migration_plan_reports_available_from_v4_to_v5() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    fs::write_text(&layout.manifest(), v4_manifest_with_skills_bytes()).unwrap();

    let plan = Manifest::plan(&layout).unwrap().unwrap();
    assert_eq!(plan, MigrationPlan::Available { from: 4, to: 8 });
}

// -- round-trip: write, read back, exact bytes on disk -------------------

#[test]
fn write_then_read_round_trips_and_writes_canonical_bytes() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let manifest = sample_manifest();

    Manifest::write(&layout, &manifest).unwrap();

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
    let on_disk = fs::read_text(&layout.manifest()).unwrap().unwrap();
    assert_eq!(
        on_disk, expected,
        "write must produce the canonical byte format"
    );

    let read_back = Manifest::read(&layout).unwrap().unwrap();
    assert_eq!(read_back, manifest);
}

#[test]
fn write_stamps_the_version_it_wrote_over_a_legacy_schema_url() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let legacy = json::to_canonical_string(&serde_json::json!({
        "$schema": "https://ivar.run/ivar.schema.json",
        "version": 8,
        "name": "acme",
        "integration": { "strategy": "squash", "via": "local" },
        "providers": { "available": ["claude-code"], "default": "claude-code" },
        "repos": [],
    }))
    .unwrap();
    fs::write_text(&layout.manifest(), &legacy).unwrap();

    let manifest = Manifest::read(&layout).unwrap().unwrap();
    Manifest::write(&layout, &manifest).unwrap();

    let on_disk = fs::read_text(&layout.manifest()).unwrap().unwrap();
    let value: serde_json::Value = serde_json::from_str(&on_disk).unwrap();
    assert_eq!(
        value["$schema"].as_str(),
        Some("https://ivar.run/schema/8.json"),
        "a write must stamp the URL for the version it wrote, not carry the file's"
    );
}

// -- absent is Ok(None); unparseable is a hard error ----------------------

#[test]
fn absent_file_reads_as_ok_none() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);

    assert_eq!(Manifest::read(&layout).unwrap(), None);
}

#[test]
fn present_but_unparseable_file_is_a_hard_error() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    fs::write_text(&layout.manifest(), "{ not json").unwrap();

    let error = Manifest::read(&layout).unwrap_err();
    assert!(matches!(error, Error::Store(versioned::Error::Json(_))));
}

// -- unknown key is a hard error naming the key ---------------------------

#[test]
fn unknown_key_is_rejected_naming_the_key() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    fs::write_text(
            &layout.manifest(),
            r#"{"version":1,"name":"acme","providers":{"available":["claude-code"],"default":"claude-code"},"repos":[],"nickname":"oops"}"#,
        )
        .unwrap();

    let error = Manifest::read(&layout).unwrap_err();
    let message = error.to_string();
    assert!(message.contains("nickname"), "message was: {message}");
}

#[test]
fn a_capture_key_in_ivar_json_fails_validation() {
    // Capture is a user's own choice, in `.ivar/local.json`, never the hall's.
    for extra in [
        r#""capture":{"enabled":true}"#,
        r#""context":{"capture":{"enabled":true}}"#,
    ] {
        let (_dir, root) = utf8_temp_dir();
        let layout = Layout::at(root);
        fs::write_text(
            &layout.manifest(),
            &format!(
                r#"{{"version":7,"name":"acme","providers":{{"available":["claude-code"],"default":"claude-code"}},"repos":[],{extra}}}"#
            ),
        )
        .unwrap();
        let message = Manifest::read(&layout).unwrap_err().to_string();
        assert!(message.contains("capture"), "{extra}: {message}");
    }
}

// -- a hand-edited traversal in a repo name is rejected at deserialize ----

#[test]
fn repo_name_traversal_is_rejected_when_deserialized() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    fs::write_text(
            &layout.manifest(),
            r#"{"version":1,"name":"acme","providers":{"available":["claude-code"],"default":"claude-code"},"repos":[
                {"name":"../etc","url":"a","default_branch":"main"}
            ]}"#,
        )
        .unwrap();

    let error = Manifest::read(&layout).unwrap_err();
    assert!(matches!(
        error,
        Error::Store(versioned::Error::Deserialize { .. })
    ));
}

// -- no version field is rejected, not adopted as v0 ----------------------

#[test]
fn missing_version_field_is_rejected_not_adopted_as_v0() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let original = r#"{"name":"acme","providers":{"available":["claude-code"],"default":"claude-code"},"repos":[]}"#;
    fs::write_text(&layout.manifest(), original).unwrap();

    let error = Manifest::read(&layout).unwrap_err();
    assert!(matches!(error, Error::MissingVersion { .. }));

    let bytes_after = fs::read_bytes(&layout.manifest()).unwrap().unwrap();
    assert_eq!(
        bytes_after,
        original.as_bytes(),
        "refusing an unversioned file must not touch it"
    );
}

// -- a version newer than current is refused, file untouched -------------

#[test]
fn version_newer_than_current_is_refused_and_the_file_is_untouched() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let original = r#"{"version":99,"name":"from-the-future","providers":{"available":["claude-code"],"default":"claude-code"},"repos":[]}"#;
    fs::write_text(&layout.manifest(), original).unwrap();

    let error = Manifest::read(&layout).unwrap_err();
    match &error {
        Error::Store(versioned::Error::TooNew { found, highest, .. }) => {
            assert_eq!(*found, 99);
            assert_eq!(*highest, 8);
        }
        other => panic!("expected TooNew, got {other:?}"),
    }

    let bytes_after = fs::read_bytes(&layout.manifest()).unwrap().unwrap();
    assert_eq!(bytes_after, original.as_bytes());
}

// -- Policy::Committed: a plain read never rewrites the file -------------

#[test]
fn committed_policy_read_never_rewrites_the_file() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    // Valid v1 data, deliberately not in canonical form (unsorted keys, no
    // trailing newline). A plain `read` must never rewrite this to
    // canonical form on its own — only an explicit `write` does that.
    let original = r#"{"repos":[],"name":"acme","version":1,"providers":{"default":"claude-code","available":["claude-code"]}}"#;
    fs::write_text(&layout.manifest(), original).unwrap();

    let manifest = Manifest::read(&layout).unwrap().unwrap();
    assert_eq!(manifest.name().as_str(), "acme");

    let bytes_after = fs::read_bytes(&layout.manifest()).unwrap().unwrap();
    assert_eq!(
        bytes_after,
        original.as_bytes(),
        "read must never rewrite a committed file"
    );
}

#[test]
fn write_refuses_when_on_disk_is_older_than_current_and_leaves_it_untouched() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let original = r#"{"name":"acme","providers":{"available":["claude-code"],"default":"claude-code"},"repos":[]}"#;
    fs::write_text(&layout.manifest(), original).unwrap();

    let error = Manifest::write(&layout, &sample_manifest()).unwrap_err();
    assert!(matches!(
        error,
        Error::Store(versioned::Error::CommittedRefusesImplicitUpgrade { .. })
    ));

    let bytes_after = fs::read_bytes(&layout.manifest()).unwrap().unwrap();
    assert_eq!(bytes_after, original.as_bytes());
}
