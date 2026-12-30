//! A promoted repo the approved plan leaves out.

use super::*;

fn promoted_checkout_with_plan(repos: Option<&str>) -> (tempfile::TempDir, Utf8PathBuf, Ctx) {
    let (guard, root) = hall_with_feature();
    let ctx = Ctx::new(root.clone());
    promote::promote(
        &ctx,
        PromoteInput {
            feature: "checkout".to_owned(),
            repo: "api".to_owned(),
            base: None,
        },
    )
    .unwrap();
    if let Some(repos) = repos {
        let layout = Layout::at(root.clone());
        let plan_dir = layout.plan_dir(&FeatureName::new("checkout").unwrap());
        std::fs::create_dir_all(&plan_dir).unwrap();
        std::fs::write(
            plan_dir.join("plan.md"),
            format!("---\nrepos: [{repos}]\n---\n# Plan\n"),
        )
        .unwrap();
    }
    (guard, root, ctx)
}

fn api_outside_plan(ctx: &Ctx) -> bool {
    let report = status(
        ctx,
        StatusInput {
            feature: "checkout".to_owned(),
            recursive: false,
            attention: false,
        },
    )
    .unwrap();
    assert!(report.is_clean());
    report.value.repos[0].outside_plan
}

#[test]
fn status_flags_a_clean_promotion_the_plan_leaves_out() {
    let (_guard, _root, ctx) = promoted_checkout_with_plan(Some("web"));

    assert!(api_outside_plan(&ctx));
}

#[test]
fn status_does_not_flag_a_repo_the_plan_lists() {
    let (_guard, _root, ctx) = promoted_checkout_with_plan(Some("api"));

    assert!(!api_outside_plan(&ctx));
}

#[test]
fn status_does_not_flag_when_the_plan_declares_no_repos() {
    let (_guard, _root, ctx) = promoted_checkout_with_plan(None);

    assert!(!api_outside_plan(&ctx));
}

#[test]
fn status_does_not_flag_a_left_out_repo_that_carries_work() {
    let (_guard, root, ctx) = promoted_checkout_with_plan(Some("web"));
    std::fs::write(root.join(".ivar/repos/api/checkout/wip.txt"), "wip\n").unwrap();

    assert!(!api_outside_plan(&ctx));
}
