//! A repo declared at an address with a credential: git and the fingerprint use
//! it, and nothing deliver prints shows it.

use super::fixture::*;
use super::*;

/// Declare `api` at an address that carries `credential` and still reaches its
/// origin, and return that address.
fn declare_with(root: &Utf8Path, credential: &str, origin: &str) -> String {
    let url = format!("file://me:{credential}@localhost{origin}");
    let layout = Layout::at(root.to_path_buf());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let declared = Repo::new(
        RepoName::new("api").unwrap(),
        url.clone(),
        BranchName::new("main").unwrap(),
    );
    let manifest = Manifest::new(
        manifest.name().clone(),
        manifest.providers().clone(),
        vec![declared],
    )
    .unwrap();
    Manifest::write(&layout, &manifest).unwrap();
    url
}

/// Both surfaces of `report`: the text and `--json`.
fn printed(report: &Report<DeliverOutcome>) -> String {
    let mut out = Vec::new();
    report.value.write_human(&mut out).unwrap();
    let json = serde_json::to_string(report).unwrap();
    format!("{}{json}", String::from_utf8(out).unwrap())
}

#[test]
fn deliver_uses_the_credential_in_an_address_without_showing_it() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    approve_through_plan(&root);
    let origin = origin_of(&root, "api");
    declare_with(&root, "s3cr3t", &origin);
    let ctx = Ctx::new(root.clone());

    let land = deliver(&ctx, land_preview_input("checkout")).unwrap();
    let push = deliver(&ctx, preview_input("checkout")).unwrap();
    let fingerprint = &push.value.preview.fingerprint;
    let applied = deliver(&ctx, apply_input("checkout", fingerprint)).unwrap();

    for report in [&land, &push, &applied] {
        let printed = printed(report);
        assert!(printed.contains("file://***@localhost"), "{printed}");
        assert!(!printed.contains("s3cr3t"), "{printed}");
    }
    assert!(remote_ref(&origin, "checkout").is_some());
}

#[test]
fn a_fingerprint_covers_the_credential_it_does_not_show() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    approve_through_plan(&root);
    let origin = origin_of(&root, "api");
    declare_with(&root, "s3cr3t", &origin);
    let ctx = Ctx::new(root.clone());
    let approved = deliver(&ctx, preview_input("checkout")).unwrap();

    declare_with(&root, "0th3r", &origin);
    let input = apply_input("checkout", &approved.value.preview.fingerprint);
    let failure = deliver(&ctx, input).unwrap_err();

    assert_eq!(failure.code, "deliver.fingerprint_mismatch");
}

#[test]
fn the_recovery_of_a_refused_push_never_shows_the_credential() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    let origin = origin_of(&root, "api");
    let url = declare_with(&root, "s3cr3t", &origin);
    let ctx = Ctx::new(root.clone());
    let mut preview = deliver(&ctx, preview_input("checkout"))
        .unwrap()
        .value
        .preview;
    preview.repos[0].remote = url;
    // Someone else publishes the branch after the preview.
    let origin = Utf8Path::new(&origin);
    git(origin, &["checkout", "-b", "checkout"]);
    git(origin, &["commit", "--allow-empty", "-m", "stranger"]);
    git(origin, &["checkout", "main"]);
    let layout = Layout::at(root);
    let name = FeatureName::new("checkout").unwrap();

    let report = crate::action::feature::deliver::push::execute(
        &crate::git::System,
        &layout,
        &Manifest::read(&layout).unwrap().unwrap(),
        &name,
        &read_feature(&layout, &name).unwrap(),
        preview,
    )
    .unwrap();

    let fix = report.value.pushes[0].fix.as_ref().expect("a recovery");
    assert_eq!(fix.code, "deliver.force_with_lease");
    assert!(fix.what.contains("file://***@localhost"), "{fix:?}");
    // `origin` is the same address in the clone, so the command still runs.
    let command = fix.command.as_deref().unwrap();
    assert!(
        command.ends_with(" origin checkout:refs/heads/checkout"),
        "{command}"
    );
}
