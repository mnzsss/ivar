#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::error::Status;
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::test_support::{hall_root, seeded_hall};

#[test]
fn create_makes_the_feature_directory_and_records_the_feature() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());

    let report = create(
        &ctx,
        CreateInput {
            name: "checkout".to_owned(),
            branch: None,
            base: None,
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();

    assert!(report.is_clean());
    assert_eq!(report.value.name.as_str(), "checkout");
    assert_eq!(report.value.branch.as_str(), "checkout");
    assert!(fs::is_file(&root.join(".ivar/features/checkout/feature.json")).unwrap());
}

#[test]
fn create_rejects_a_feature_that_already_exists() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());
    create(
        &ctx,
        CreateInput {
            name: "checkout".to_owned(),
            branch: None,
            base: None,
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();

    let error = create(
        &ctx,
        CreateInput {
            name: "checkout".to_owned(),
            branch: None,
            base: None,
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap_err();

    assert_eq!(error.status, Status::Blocked);
    assert_eq!(error.code, "feature.already_exists");
}

#[test]
fn create_outside_a_hall_is_blocked() {
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root);

    let failure = create(
        &ctx,
        CreateInput {
            name: "checkout".to_owned(),
            branch: None,
            base: None,
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "hall.not_found");
}

#[test]
fn create_rejects_an_invalid_name() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root);

    let failure = create(
        &ctx,
        CreateInput {
            name: "../etc".to_owned(),
            branch: None,
            base: None,
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap_err();

    assert_eq!(failure.status, Status::Blocked);
    assert_eq!(failure.code, "name.not_a_segment");
}

/// The whole point of the option: `feat/login` is a fine branch and an
/// impossible feature name, so without this the branch is unreachable.
#[test]
fn an_explicit_branch_may_be_one_a_feature_name_could_not_spell() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());

    let report = create(
        &ctx,
        CreateInput {
            name: "login".to_owned(),
            branch: Some("feat/login".to_owned()),
            base: None,
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();

    assert_eq!(report.value.name.as_str(), "login");
    assert_eq!(report.value.branch.as_str(), "feat/login");
    assert!(fs::is_file(&root.join(".ivar/features/login/feature.json")).unwrap());
}

/// The branch is still validated — `--branch` is not a hole in the rules.
#[test]
fn an_explicit_branch_is_still_validated() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root);

    let failure = create(
        &ctx,
        CreateInput {
            name: "login".to_owned(),
            branch: Some("../etc".to_owned()),
            base: None,
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap_err();

    assert_eq!(failure.status, Status::Blocked);
}

#[test]
fn the_human_surface_names_the_feature_branch_and_root() {
    let outcome = CreateOutcome {
        linear: None,
        root: Utf8PathBuf::from("/hall"),
        name: FeatureName::new("checkout").unwrap(),
        branch: BranchName::new("checkout").unwrap(),
        base: None,
        parent: None,
    };

    let mut out = Vec::new();
    outcome.write_human(&mut out).unwrap();

    assert_eq!(
        String::from_utf8(out).unwrap(),
        "Created feature `checkout` (branch: checkout) in /hall\n"
    );
}

#[test]
fn the_human_surface_names_the_base_when_declared() {
    let outcome = CreateOutcome {
        linear: None,
        root: Utf8PathBuf::from("/hall"),
        name: FeatureName::new("checkout").unwrap(),
        branch: BranchName::new("checkout").unwrap(),
        base: Some(BranchName::new("develop").unwrap()),
        parent: None,
    };

    let mut out = Vec::new();
    outcome.write_human(&mut out).unwrap();

    assert_eq!(
        String::from_utf8(out).unwrap(),
        "Created feature `checkout` (branch: checkout, base: develop) in /hall\n"
    );
}

#[test]
fn the_human_surface_of_a_subfeature_names_the_next_steps() {
    let outcome = CreateOutcome {
        linear: None,
        root: Utf8PathBuf::from("/hall"),
        name: FeatureName::new("checkout-ui").unwrap(),
        branch: BranchName::new("checkout-ui").unwrap(),
        base: Some(BranchName::new("checkout").unwrap()),
        parent: Some(FeatureName::new("checkout").unwrap()),
    };

    let mut out = Vec::new();
    outcome.write_human(&mut out).unwrap();

    assert_eq!(
        String::from_utf8(out).unwrap(),
        "Created subfeature `checkout-ui` of `checkout` (branch: checkout-ui, base: checkout) in /hall\n\
         Next: promote a repo into `checkout` before `checkout-ui` (`ivar feature promote checkout <repo>`).\n\
         Before `ivar feature integrate checkout-ui`, approve its plan: `ivar plan create checkout-ui plan`, then `ivar plan approve checkout-ui plan`.\n"
    );
}

/// `--base` declares the branch new promotions should start from — recorded
/// on the feature so `promote` can read it back.
#[test]
fn create_records_the_declared_base() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());

    let report = create(
        &ctx,
        CreateInput {
            name: "checkout".to_owned(),
            branch: None,
            base: Some("develop".to_owned()),
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();

    assert_eq!(report.value.base, Some(BranchName::new("develop").unwrap()));
    let feature = Feature::read(
        &Layout::at(root.clone()),
        &FeatureName::new("checkout").unwrap(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(feature.base, Some(BranchName::new("develop").unwrap()));
}

/// Without `--base` the field stays absent — a feature's base is undeclared
/// by default, and each repo's own default branch stands in.
#[test]
fn create_leaves_the_base_absent_without_the_flag() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());

    let report = create(
        &ctx,
        CreateInput {
            name: "checkout".to_owned(),
            branch: None,
            base: None,
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();

    assert_eq!(report.value.base, None);
    let feature = Feature::read(&Layout::at(root), &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(feature.base, None);
}

/// `--base` is still validated — it is not a hole in the naming rules.
#[test]
fn create_rejects_an_invalid_base() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root);

    let failure = create(
        &ctx,
        CreateInput {
            name: "checkout".to_owned(),
            branch: None,
            base: Some("../etc".to_owned()),
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap_err();

    assert_eq!(failure.status, Status::Blocked);
}
