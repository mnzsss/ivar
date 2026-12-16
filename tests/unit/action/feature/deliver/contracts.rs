use super::fixture::*;
use super::*;

use crate::action::feature::demote::{self, DemoteInput};
use crate::domain::contract::ParticipantSource;

const CONFIG: &str = r#"{"version":1,"contracts":[{
    "id":"checkout-api","decision":"checkout-payload",
    "producer":{"repo":"api","paths":["work.md"]},
    "consumer":{"repo":"web","paths":["src/checkout"]},
    "script":"verify-checkout.sh"}]}"#;

fn write(root: &Utf8Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn declare(root: &Utf8Path, config: &str) {
    write(root, "ivar.contracts.json", config);
}

fn provide_files(root: &Utf8Path) {
    write(
        root,
        "docs/memory/decision/checkout-payload.md",
        "decision\n",
    );
    write(root, ".ivar/scripts/verify-checkout.sh", "#!/bin/sh\n");
}

fn preview(root: &Utf8Path) -> Result<crate::domain::feature::DeliveryPreview, Failure> {
    deliver(&Ctx::new(root.to_owned()), preview_input("checkout"))
        .map(|report| report.value.preview)
}

#[test]
fn no_file_or_an_empty_list_keeps_the_current_flow() {
    let (_guard, root) = hall_with_promoted(&["api", "web"]);
    assert!(preview(&root).unwrap().contracts.is_empty());
    declare(&root, r#"{"version":1,"contracts":[]}"#);
    let preview = preview(&root).unwrap();
    assert!(preview.contracts.is_empty());
    let json = serde_json::to_value(&preview).unwrap();
    assert!(json.get("contracts").is_none());
}

#[test]
fn a_triggered_contract_is_listed_with_its_evidence_and_never_runs() {
    let (_guard, root) = hall_with_promoted(&["api", "web"]);
    declare(&root, CONFIG);
    provide_files(&root);
    let preview = preview(&root).unwrap();
    let [contract] = preview.contracts.as_slice() else {
        panic!("was: {:?}", preview.contracts);
    };
    assert_eq!(contract.id, "checkout-api");
    assert!(contract.blockers.is_empty(), "{:?}", contract.blockers);
    assert!(contract.decision_sha256.is_some() && contract.script_sha256.is_some());
    assert_eq!(contract.config_sha256.len(), 64);
    assert!(contract.producer.changed);
    assert!(!contract.consumer.changed);
    let api = preview
        .repos
        .iter()
        .find(|r| r.repo.as_str() == "api")
        .unwrap();
    assert_eq!(contract.producer.sha, api.source_sha);
    assert_eq!(contract.producer.source, ParticipantSource::Promoted);
}

#[test]
fn a_change_outside_the_declared_paths_triggers_nothing() {
    let (_guard, root) = hall_with_promoted(&["api", "web"]);
    declare(&root, &CONFIG.replace("work.md", "schema"));
    assert!(preview(&root).unwrap().contracts.is_empty());
}

#[test]
fn the_contract_file_changes_the_fingerprint_and_missing_files_block() {
    let (_guard, root) = hall_with_promoted(&["api", "web"]);
    let before = preview(&root).unwrap().fingerprint;
    declare(&root, CONFIG);
    let preview = preview(&root).unwrap();
    assert_ne!(preview.fingerprint, before);
    let blockers = &preview.contracts[0].blockers;
    assert_eq!(blockers.len(), 2, "{blockers:?}");
    let outcome = deliver(&Ctx::new(root.clone()), preview_input("checkout")).unwrap();
    assert!(
        outcome
            .value
            .blockers
            .iter()
            .any(|b| b.starts_with("contract `checkout-api`")),
        "{:?}",
        outcome.value.blockers
    );
}

#[test]
fn only_omitting_a_triggered_participant_blocks_without_widening() {
    let (_guard, root) = hall_with_promoted(&["api", "web"]);
    declare(&root, CONFIG);
    provide_files(&root);
    let mut input = preview_input("checkout");
    input.only = vec!["api".to_owned()];
    let preview = deliver(&Ctx::new(root.clone()), input)
        .unwrap()
        .value
        .preview;
    assert_eq!(preview.repos.len(), 1);
    let blockers = &preview.contracts[0].blockers;
    assert!(
        blockers
            .iter()
            .any(|b| b.contains("`web`") && b.contains("--only")),
        "{blockers:?}"
    );
}

#[test]
fn a_never_promoted_participant_is_context_from_a_clean_default_checkout() {
    let (_guard, root) = hall_with_promoted(&["api", "web"]);
    demote::demote(
        &Ctx::new(root.clone()),
        DemoteInput {
            feature: "checkout".to_owned(),
            repo: "web".to_owned(),
            remove_worktree: false,
        },
    )
    .unwrap();
    declare(&root, CONFIG);
    provide_files(&root);
    let preview = preview(&root).unwrap();
    let contract = &preview.contracts[0];
    assert_eq!(contract.consumer.source, ParticipantSource::Context);
    assert!(contract.consumer.sha.is_some());
    assert!(contract.blockers.is_empty(), "{:?}", contract.blockers);

    // A dirty default checkout is no longer faithful context.
    let layout = Layout::at(root.clone());
    let web = layout.repo_worktree(
        &RepoName::new("web").unwrap(),
        &BranchName::new("main").unwrap(),
    );
    std::fs::write(web.join("dirty.txt"), "x").unwrap();
    git(&web, &["add", "dirty.txt"]);
    let preview = self::preview(&root).unwrap();
    assert!(
        preview.contracts[0]
            .blockers
            .iter()
            .any(|b| b.contains("cannot be context")),
        "{:?}",
        preview.contracts[0].blockers
    );
}

#[test]
fn invalid_declarations_and_symlinks_are_refused() {
    let (_guard, root) = hall_with_promoted(&["api", "web"]);
    declare(&root, &CONFIG.replace("\"web\"", "\"ghost\""));
    let failure = preview(&root).unwrap_err();
    assert_eq!(failure.code, "deliver.contract_invalid");
    assert!(failure.what.contains("checkout-api"));

    declare(&root, CONFIG);
    write(&root, "elsewhere.sh", "#!/bin/sh\n");
    write(&root, "docs/memory/decision/checkout-payload.md", "d\n");
    std::fs::create_dir_all(root.join(".ivar/scripts")).unwrap();
    std::os::unix::fs::symlink(
        root.join("elsewhere.sh"),
        root.join(".ivar/scripts/verify-checkout.sh"),
    )
    .unwrap();
    let failure = preview(&root).unwrap_err();
    assert_eq!(failure.code, "deliver.contract_invalid");
    assert!(failure.what.contains("symbolic link"), "{}", failure.what);
}
