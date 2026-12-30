//! When an apply records that nobody compared the feature with Linear.

use super::fixture::*;
use super::*;
use crate::store::feature::linear::LinearLink;

fn set_checks(root: &Utf8Path, check: &str) {
    let layout = Layout::at(root.to_path_buf());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let repos = manifest
        .repos()
        .iter()
        .map(|repo| repo.clone().with_checks(vec![check.to_owned()]))
        .collect();
    let manifest =
        Manifest::new(manifest.name().clone(), manifest.providers().clone(), repos).unwrap();
    Manifest::write(&layout, &manifest).unwrap();
}

#[test]
fn a_skip_is_recorded_only_once_the_checks_let_the_push_go() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    approve_through_plan(&root);
    let layout = Layout::at(root.clone());
    let feature = FeatureName::new("checkout").unwrap();
    LinearLink::new("ABC-1".to_owned(), "https://linear.app/x".to_owned(), true)
        .write(&layout, &feature)
        .unwrap();
    // The hall declares no Linear server, so nothing can be compared.
    let ctx = Ctx::new(root.clone()).with_linear_skip(Some("no server here".to_owned()));
    let apply = || {
        let preview = deliver(&ctx, preview_input("checkout")).unwrap().value;
        deliver(&ctx, apply_input("checkout", &preview.preview.fingerprint))
    };
    let skipped = || {
        let link = LinearLink::read(&layout, &feature).unwrap().unwrap();
        link.skipped.len()
    };

    set_checks(&root, "git commit --allow-empty -q -m drift");
    assert_eq!(apply().unwrap_err().code, "deliver.evidence_changed");
    assert_eq!(skipped(), 0);

    set_checks(&root, "exit 0");
    let delivered = apply().unwrap();
    assert!(delivered.value.pushes[0].ok);
    assert!(
        delivered
            .warnings
            .iter()
            .any(|warning| warning.code == "linear.check_skipped")
    );
    assert_eq!(skipped(), 1);
}
