#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use camino::Utf8PathBuf;

use super::*;
use crate::store::layout::PORTABLE_PATHS;
use crate::test_support::utf8_temp_dir;

fn checkout() -> FeatureName {
    FeatureName::new("checkout").unwrap()
}

#[test]
fn remote_record_portable_paths_are_exactly_the_durable_feature_files() {
    assert_eq!(
        PORTABLE_PATHS,
        &[
            "feature.json",
            "discovery.md",
            "requirements.md",
            "analysis.md",
            "plan.md",
            "tasks",
            "planning/approvals.json",
            "planning/linear.json",
            "execution",
            "review/comments.json",
        ]
    );
    for local in [
        "sessions",
        "integration",
        "remote.json",
        ".pull-staging",
        "state.json",
    ] {
        assert!(
            !PORTABLE_PATHS.iter().any(|path| path.starts_with(local)),
            "`{local}` is machine-local and must never be portable"
        );
    }
    assert!(
        PORTABLE_PATHS
            .iter()
            .all(|path| !path.ends_with(".lock") && !path.ends_with(".log")),
        "locks and logs are machine-local"
    );
}

#[test]
fn remote_record_and_pull_staging_live_in_the_feature_dir() {
    let layout = Layout::at(Utf8PathBuf::from("/hall"));

    assert_eq!(
        layout.remote_record(&checkout()),
        Utf8PathBuf::from("/hall/.ivar/features/checkout/remote.json")
    );
    assert_eq!(
        layout.pull_staging_dir(&checkout()),
        Utf8PathBuf::from("/hall/.ivar/features/checkout/.pull-staging")
    );
}

#[test]
fn remote_record_reads_as_version_one_with_nothing_seen_when_missing() {
    let (_guard, root) = utf8_temp_dir();
    let layout = Layout::at(root);

    let record = RemoteRecord::read(&layout, &checkout()).unwrap();

    assert_eq!(
        record,
        RemoteRecord {
            version: 1,
            snapshot: None,
            tree: None,
            branches: BTreeMap::new(),
        }
    );
    assert!(
        !layout.remote_record(&checkout()).exists(),
        "a read never writes"
    );
}

#[test]
fn remote_record_round_trips_the_snapshot_and_branch_tips() {
    let (_guard, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let record = RemoteRecord {
        version: 1,
        snapshot: Some("0123456789abcdef0123456789abcdef01234567".to_owned()),
        tree: Some("fedcba9876543210fedcba9876543210fedcba98".to_owned()),
        branches: BTreeMap::from([(
            "api".to_owned(),
            "89abcdef0123456789abcdef0123456789abcdef".to_owned(),
        )]),
    };

    record.write(&layout, &checkout()).unwrap();

    assert_eq!(RemoteRecord::read(&layout, &checkout()).unwrap(), record);
    let text = std::fs::read_to_string(layout.remote_record(&checkout())).unwrap();
    assert!(text.contains("\"version\": 1"), "{text}");
}

#[test]
fn remote_record_refuses_a_file_newer_than_this_binary() {
    let (_guard, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let path = layout.remote_record(&checkout());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{"version": 2, "snapshot": null, "branches": {}}"#).unwrap();

    let failure = RemoteRecord::read(&layout, &checkout()).unwrap_err();

    assert_eq!(failure.code, "store.version_too_new");
}

#[test]
fn remote_record_reads_a_file_without_a_tree_as_never_compared() {
    let (_guard, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let path = layout.remote_record(&checkout());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        r#"{"version": 1, "snapshot": "abc", "branches": {}}"#,
    )
    .unwrap();

    let record = RemoteRecord::read(&layout, &checkout()).unwrap();

    assert_eq!(record.snapshot.as_deref(), Some("abc"));
    assert_eq!(record.tree, None);
}
