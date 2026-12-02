use super::super::teardown::remove_node_dir;
use crate::action::feature::remote::lifecycle::tests::{checkout, pushed_hall, remote_tip};
use crate::store::layout::Layout;

#[test]
fn cleanup_removes_the_snapshot_ref_with_the_feature_directory() {
    let (_guard, root, remote) = pushed_hall();
    let layout = Layout::at(root.clone());

    let warnings = remove_node_dir(&layout, &checkout()).unwrap();

    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(!layout.feature_dir(&checkout()).exists());
    assert_eq!(
        remote_tip(&root, &remote, "refs/ivar/features/checkout"),
        None
    );
}
