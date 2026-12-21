use super::super::plan;
use super::super::steps::{Step, perform_step, undo_step};
use crate::action::feature::remote::lifecycle::tests::{checkout, git, pushed_hall, remote_tip};
use crate::action::read_manifest;
use crate::domain::feature::Feature;
use crate::domain::name::FeatureName;
use crate::git::System;
use crate::store::layout::Layout;

const CHECKOUT_REF: &str = "refs/ivar/features/checkout";
const BILLING_REF: &str = "refs/ivar/features/billing";

fn billing_plan(layout: &Layout) -> plan::RenamePlan {
    let manifest = read_manifest(layout).unwrap();
    let source = Feature::read_or_not_found(layout, &checkout()).unwrap();
    let billing = FeatureName::new("billing").unwrap();
    let (plan, blockers) = plan::build(
        layout,
        &crate::store::workflow_state::hold(layout).unwrap(),
        &manifest,
        &System,
        &source,
        billing,
        None,
    )
    .unwrap();
    assert!(blockers.is_empty(), "{blockers:?}");
    plan
}

#[test]
fn rename_rollback_puts_the_snapshot_ref_back_under_the_old_name() {
    let (_guard, root, remote) = pushed_hall();
    let layout = Layout::at(root.clone());
    let manifest = read_manifest(&layout).unwrap();
    let plan = billing_plan(&layout);
    let tip = remote_tip(&root, &remote, CHECKOUT_REF).unwrap();

    let next = perform_step(&layout, &manifest, &System, &plan, Step::RemoteOps).unwrap();
    assert_eq!(next, Step::MoveFeatureDir);
    assert_eq!(remote_tip(&root, &remote, BILLING_REF), Some(tip.clone()));
    assert_eq!(remote_tip(&root, &remote, CHECKOUT_REF), None);

    // A resumed rename runs the step again: both halves are already done.
    perform_step(&layout, &manifest, &System, &plan, Step::RemoteOps).unwrap();

    let back = undo_step(&layout, &manifest, &System, &plan, Step::RemoteOps).unwrap();
    assert_eq!(back, Step::MoveWorktrees);
    assert_eq!(remote_tip(&root, &remote, CHECKOUT_REF), Some(tip));
    assert_eq!(remote_tip(&root, &remote, BILLING_REF), None);
}

#[test]
fn rename_rollback_leaves_a_ref_another_machine_pushed() {
    let (_guard, root, remote) = pushed_hall();
    let layout = Layout::at(root.clone());
    let manifest = read_manifest(&layout).unwrap();
    let plan = billing_plan(&layout);
    let tip = remote_tip(&root, &remote, CHECKOUT_REF).unwrap();
    // Between the plan and the step, another machine takes the new name.
    git(&root, &["push", "origin", &format!("HEAD:{BILLING_REF}")]);
    let other = git(&root, &["rev-parse", "HEAD"]);

    assert!(perform_step(&layout, &manifest, &System, &plan, Step::RemoteOps).is_err());
    undo_step(&layout, &manifest, &System, &plan, Step::RemoteOps).unwrap();

    assert_eq!(remote_tip(&root, &remote, BILLING_REF), Some(other));
    assert_eq!(remote_tip(&root, &remote, CHECKOUT_REF), Some(tip));
}
