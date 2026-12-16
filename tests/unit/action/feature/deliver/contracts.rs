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

const HEADER: &str =
    "#!/usr/bin/env bash\n# description: Verify checkout.\n# usage: verify-checkout.sh\n";

fn approve(root: &Utf8Path, rel: &str) {
    crate::action::script::approve::approve(&Ctx::new(root.to_owned()), &root.join(rel)).unwrap();
}

/// The decision page and an approved script running `body`, plus the approved
/// declaration already on disk.
fn provide_script(root: &Utf8Path, body: &str) {
    write(
        root,
        "docs/memory/decision/checkout-payload.md",
        "decision\n",
    );
    write(
        root,
        ".ivar/scripts/verify-checkout.sh",
        &format!("{HEADER}{body}\n"),
    );
    approve(root, "ivar.contracts.json");
    approve(root, ".ivar/scripts/verify-checkout.sh");
}

fn provide_files(root: &Utf8Path) {
    provide_script(root, "exit 0");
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
    assert_eq!(blockers.len(), 3, "{blockers:?}");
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

const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn evidence(released: bool, candidate: bool) -> String {
    format!(
        "echo '{{\"version\":1,\"artifacts\":[{{\"role\":\"released\",\"sha256\":\"{SHA_A}\",\"passed\":{released}}},{{\"role\":\"candidate\",\"sha256\":\"{SHA_B}\",\"passed\":{candidate}}}]}}'"
    )
}

/// A hall whose `checkout` contract runs `body`, approved and ready to apply.
fn ready(body: &str) -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = hall_with_promoted(&["api", "web"]);
    declare(&root, CONFIG);
    provide_script(&root, body);
    approve_through_plan(&root);
    (guard, root)
}

fn apply(root: &Utf8Path) -> Result<Report<DeliverOutcome>, Failure> {
    let ctx = Ctx::new(root.to_owned());
    let fingerprint = preview(root).unwrap().fingerprint;
    deliver(&ctx, apply_input("checkout", &fingerprint))
}

fn remote_has_branch(root: &Utf8Path, repo: &str) -> bool {
    let origin = root.parent().unwrap().join("origins").join(repo);
    std::process::Command::new("git")
        .args(["rev-parse", "--verify", "--quiet", "refs/heads/checkout"])
        .current_dir(origin)
        .status()
        .unwrap()
        .success()
}

#[test]
fn an_approved_passing_script_runs_before_the_push_and_is_reported() {
    let body = format!(
        "[ \"$#\" = 4 ] || exit 3\n[ \"$(pwd -P)\" = \"$(cd \"$2\" && pwd -P)\" ] || exit 4\n[ -z \"$BASH_ENV\" ] || exit 5\n{}",
        evidence(true, true)
    );
    let (_guard, root) = ready(&body);
    let report = apply(&root).unwrap();
    let [result] = report.value.contract_results.as_slice() else {
        panic!("was: {:?}", report.value.contract_results);
    };
    assert_eq!(result.id, "checkout-api");
    assert_eq!(result.exit_code, 0);
    assert_eq!(result.artifacts.len(), 2);
    assert_eq!(result.producer_sha.len(), 40);
    assert_eq!(result.script_sha256.len(), 64);
    assert!(remote_has_branch(&root, "api"));
    let json = serde_json::to_string(&report.value.contract_results).unwrap();
    assert!(!json.contains("stdout") && !json.contains("stderr"));
}

#[test]
fn a_script_that_prints_nothing_is_judged_by_its_exit_code() {
    let (_guard, root) = ready("exit 0");
    let report = apply(&root).unwrap();
    assert!(report.value.contract_results[0].artifacts.is_empty());
}

#[test]
fn a_failing_script_refuses_and_nothing_is_pushed() {
    let (_guard, root) = ready("echo secret-output; exit 7");
    let failure = apply(&root).unwrap_err();
    assert_eq!(failure.code, "deliver.contract_failed");
    let details = failure.details.clone().unwrap();
    assert_eq!(details["exit_code"], 7);
    assert_eq!(details["producer"]["repo"], "api");
    assert_eq!(details["consumer"]["repo"], "web");
    assert!(!format!("{failure:?}").contains("secret-output"));
    assert!(!remote_has_branch(&root, "api"));
    assert!(!remote_has_branch(&root, "web"));
}

#[test]
fn malformed_evidence_refuses() {
    for body in [
        "echo not-json".to_owned(),
        "echo '{\"version\":1,\"artifacts\":[]}'".to_owned(),
        evidence(true, true).replace("\"candidate\"", "\"released\""),
        evidence(true, true).replace("}]}", ",\"extra\":1}]}"),
    ] {
        let (_guard, root) = ready(&body);
        let failure = apply(&root).unwrap_err();
        assert_eq!(failure.code, "deliver.contract_failed", "{body}");
        assert!(!remote_has_branch(&root, "api"));
    }
}

#[test]
fn a_failed_artifact_names_its_role() {
    let (_guard, root) = ready(&evidence(true, false));
    let failure = apply(&root).unwrap_err();
    assert_eq!(failure.code, "deliver.contract_failed");
    let details = failure.details.unwrap();
    assert_eq!(details["failed_roles"], serde_json::json!(["candidate"]));
    assert!(!remote_has_branch(&root, "api"));
}

#[test]
fn a_script_edited_after_approval_blocks_the_preview_and_the_apply() {
    let (_guard, root) = ready("exit 0");
    write(
        &root,
        ".ivar/scripts/verify-checkout.sh",
        &format!("{HEADER}exit 1 # edited\n"),
    );
    let preview = preview(&root).unwrap();
    assert!(
        preview.contracts[0]
            .blockers
            .iter()
            .any(|b| b.contains("not approved") && b.contains("changed since approval")),
        "{:?}",
        preview.contracts[0].blockers
    );
    let failure = apply(&root).unwrap_err();
    assert_eq!(failure.code, "deliver.blocked");
    assert!(!remote_has_branch(&root, "api"));
}

#[test]
fn an_unapproved_declaration_blocks() {
    let (_guard, root) = ready("exit 0");
    declare(&root, &format!("{CONFIG}\n"));
    let preview = preview(&root).unwrap();
    assert!(
        preview.contracts[0]
            .blockers
            .iter()
            .any(|b| b.contains("`ivar.contracts.json` is not approved")),
        "{:?}",
        preview.contracts[0].blockers
    );
}

#[test]
fn a_declaration_that_was_approved_and_vanished_refuses_until_restored() {
    let (_guard, root) = ready("exit 0");
    std::fs::remove_file(root.join("ivar.contracts.json")).unwrap();
    let failure = apply(&root).unwrap_err();
    assert_eq!(failure.code, "deliver.contract_invalid");
    assert!(!remote_has_branch(&root, "api"));

    declare(&root, r#"{"version":1,"contracts":[]}"#);
    approve(&root, "ivar.contracts.json");
    apply(&root).unwrap();
    assert!(remote_has_branch(&root, "api"));
}

#[test]
fn a_participant_that_moves_while_the_script_runs_refuses_with_evidence_changed() {
    let (_guard, root) = ready("exit 0");
    let layout = Layout::at(root.clone());
    let api = layout.repo_worktree(
        &RepoName::new("api").unwrap(),
        &BranchName::new("checkout").unwrap(),
    );
    // The script itself commits into the producer's worktree.
    let body = format!(
        "git -C {api} -c core.hooksPath= -c user.name=t -c user.email=t@t.test commit --allow-empty -m moved -q"
    );
    write(
        &root,
        ".ivar/scripts/verify-checkout.sh",
        &format!("{HEADER}{body}\n"),
    );
    approve(&root, ".ivar/scripts/verify-checkout.sh");
    let failure = apply(&root).unwrap_err();
    assert_eq!(failure.code, "deliver.evidence_changed");
    assert!(!remote_has_branch(&root, "api"));
}
