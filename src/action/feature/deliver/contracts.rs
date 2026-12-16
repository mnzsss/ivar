//! The cross-repo contracts a delivery preview lists: which declared
//! contracts the feature's diff triggers, who participates, and what blocks.
//!
//! The preview only reads. It never runs a contract's script and never
//! fetches or changes a checkout. Applying runs each triggered contract's
//! approved script ([`run_contracts`]) before the first delivery write, then
//! re-reads every participant ([`reverify`]).

use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Read};
use std::os::unix::fs::OpenOptionsExt;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Deserialize;

use crate::domain::contract::{
    Contract, ContractParticipant, ContractSide, DeliveryContract, ParticipantSource, invalid,
    parse_contracts,
};
use crate::domain::feature::{DeliveryPreview, DeliveryRepo, Feature};
use crate::domain::name::RepoName;
use crate::domain::script::{ScriptKind, parse};
use crate::domain::script_approval::state as approval_state;
use crate::error::{Failure, FixAction};
use crate::git::{Git, TargetState};
use crate::infra::{hash, proc};
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::memory::approvals;

use super::super::base;
use super::evidence;
use super::outcome::{ArtifactRole, ContractArtifact, ContractResult};

/// The hall file that declares contracts.
const FILE: &str = "ivar.contracts.json";

/// What a promoted repo's branch says: its tip and the files it changed.
struct Promoted {
    sha: Option<String>,
    changed: Result<Vec<String>, String>,
}

/// The contracts triggered by `feature`'s diff, in ascending id order.
///
/// A missing file, or one with an empty list, returns an empty vector: the
/// flow is then exactly what it was without contracts. `selected` is the
/// delivery's selection; a triggered contract whose promoted participant is
/// outside it blocks, and the selection is never widened.
///
/// # Errors
///
/// `deliver.contract_invalid` for an unreadable or invalid declaration, or
/// for a symlink anywhere on the path of the file, a decision or a script.
pub(crate) fn applicable_contracts(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    feature: &Feature,
    selected: &[RepoName],
) -> Result<Vec<DeliveryContract>, Failure> {
    let file = layout.root().join(FILE);
    let Some(bytes) = read_regular(layout.root(), &file, None)? else {
        return Ok(Vec::new());
    };
    let text =
        std::str::from_utf8(&bytes).map_err(|_| invalid(None, "the file is not valid UTF-8"))?;
    let repos: Vec<RepoName> = manifest.repos().iter().map(|r| r.name().clone()).collect();
    let contracts = parse_contracts(text, &repos)?;
    if contracts.is_empty() {
        return Ok(Vec::new());
    }
    let config_sha256 = hash::bytes(&bytes);
    let recorded = read_approvals(layout);

    let mut promoted: BTreeMap<RepoName, Promoted> = BTreeMap::new();
    let mut triggered = Vec::new();
    for contract in &contracts {
        for side in [&contract.producer, &contract.consumer] {
            if feature.promotions.contains_key(&side.repo) && !promoted.contains_key(&side.repo) {
                promoted.insert(
                    side.repo.clone(),
                    read_promoted(git, layout, manifest, feature, &side.repo),
                );
            }
        }
        let any_promoted = feature.promotions.contains_key(&contract.producer.repo)
            || feature.promotions.contains_key(&contract.consumer.repo);
        if !any_promoted {
            continue;
        }
        let touched = |side: &ContractSide| {
            promoted
                .get(&side.repo)
                .is_some_and(|state| side_changed(state, side))
        };
        if !touched(&contract.producer) && !touched(&contract.consumer) {
            continue;
        }

        let FileEvidence {
            decision_sha256,
            script_sha256,
            mut blockers,
        } = file_evidence(layout, contract, &config_sha256, &recorded)?;
        let producer = participant(
            git,
            layout,
            manifest,
            selected,
            &promoted,
            &contract.producer,
            &mut blockers,
        );
        let consumer = participant(
            git,
            layout,
            manifest,
            selected,
            &promoted,
            &contract.consumer,
            &mut blockers,
        );
        triggered.push(DeliveryContract {
            id: contract.id.clone(),
            decision: contract.decision.clone(),
            script: contract.script.clone(),
            config_sha256: config_sha256.clone(),
            decision_sha256,
            script_sha256,
            producer,
            consumer,
            pending: vec![format!(
                "script `{}` has not run: the preview never executes commands; applying runs it before the first write",
                contract.script
            )],
            blockers,
        });
    }
    Ok(triggered)
}

/// What reading a triggered contract's files found.
struct FileEvidence {
    decision_sha256: Option<String>,
    script_sha256: Option<String>,
    blockers: Vec<String>,
}

/// The hashes of a triggered contract's decision and script, and what blocks
/// it for want of either file or an approval.
fn file_evidence(
    layout: &Layout,
    contract: &Contract,
    config_sha256: &str,
    recorded: &Result<BTreeMap<String, String>, String>,
) -> Result<FileEvidence, Failure> {
    let decision_sha256 = hash_file(
        layout.root(),
        &layout
            .docs_memory_dir()
            .join("decision")
            .join(format!("{}.md", contract.decision)),
        &contract.id,
    )?;
    let script_sha256 = hash_file(
        layout.root(),
        &layout.hall_scripts().join(&contract.script),
        &contract.id,
    )?;

    let mut blockers = Vec::new();
    if decision_sha256.is_none() {
        blockers.push(format!(
            "decision `{0}` is missing: docs/memory/decision/{0}.md does not exist",
            contract.decision
        ));
    }
    if script_sha256.is_none() {
        blockers.push(format!(
            "script `{0}` is missing: .ivar/scripts/{0} does not exist",
            contract.script
        ));
    }
    blockers.extend(approval_blockers(
        recorded,
        config_sha256,
        &contract.script,
        script_sha256.as_deref(),
    ));
    Ok(FileEvidence {
        decision_sha256,
        script_sha256,
        blockers,
    })
}

/// The contracts a preview lists: the triggered ones, with each promoted
/// participant's revision checked against the repos the delivery pushes.
pub(super) fn for_preview(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    feature: &Feature,
    selection: &BTreeSet<RepoName>,
    repos: &[DeliveryRepo],
) -> Result<Vec<DeliveryContract>, Failure> {
    let selected: Vec<RepoName> = selection.iter().cloned().collect();
    let mut contracts = applicable_contracts(git, layout, manifest, feature, &selected)?;
    reconcile(&mut contracts, selection, repos);
    Ok(contracts)
}

/// Check each promoted participant's revision against the revision the
/// delivery will push, and block a contract where they disagree.
fn reconcile(
    contracts: &mut [DeliveryContract],
    selection: &BTreeSet<RepoName>,
    repos: &[DeliveryRepo],
) {
    for contract in contracts {
        let mut found = Vec::new();
        for side in [&contract.producer, &contract.consumer] {
            if side.source != ParticipantSource::Promoted {
                continue;
            }
            match repos.iter().find(|repo| repo.repo == side.repo) {
                Some(repo) if repo.source_sha != side.sha => found.push(format!(
                    "`{}` revision read for the contract differs from the revision delivery will push; preview again",
                    side.repo
                )),
                Some(_) => {}
                None if selection.contains(&side.repo) => found.push(format!(
                    "`{}` is promoted and selected but absent from the delivery's repos; the contract cannot be checked against what delivery will push",
                    side.repo
                )),
                // Not selected: `participant` already blocks on it.
                None => {}
            }
        }
        contract.blockers.extend(found);
    }
}

fn read_promoted(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    feature: &Feature,
    repo: &RepoName,
) -> Promoted {
    let uncertain = |reason: &str, sha: Option<String>| Promoted {
        sha,
        changed: Err(reason.to_owned()),
    };
    let Some(promotion) = feature.promotions.get(repo) else {
        return uncertain("repo is not promoted", None);
    };
    let Some(declared) = manifest.repos().iter().find(|r| r.name() == repo) else {
        return uncertain("repo is no longer declared in ivar.json", None);
    };
    let bare = layout.repo_bare(repo);
    let sha = git
        .revision_commit(&bare, &format!("refs/heads/{}", feature.branch))
        .ok();
    let Some(tip) = sha.clone() else {
        return uncertain("the feature branch does not exist", None);
    };
    let worktree = layout.repo_worktree(repo, &feature.branch);
    if git.head_commit(&worktree).ok().as_deref() != Some(tip.as_str()) {
        return uncertain("the worktree is not at the feature branch tip", sha);
    }
    let base_branch = base::resolve(feature, promotion, declared.default_branch());
    let base_ref = base::fresh_base_ref(git, &bare, base_branch.as_str());
    match git.paths_changed_since_fork(&worktree, &base_ref) {
        Ok(files) => Promoted {
            sha,
            changed: Ok(files.into_iter().map(Utf8PathBuf::into_string).collect()),
        },
        Err(_) => uncertain("the diff against the base could not be read", sha),
    }
}

/// Whether a promoted side's diff touches its paths. An uncertain diff of a
/// pertinent participant counts as touched.
fn side_changed(state: &Promoted, side: &ContractSide) -> bool {
    match &state.changed {
        Ok(files) => files.iter().any(|file| side.covers(file)),
        Err(_) => true,
    }
}

fn participant(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    selected: &[RepoName],
    promoted: &BTreeMap<RepoName, Promoted>,
    side: &ContractSide,
    blockers: &mut Vec<String>,
) -> ContractParticipant {
    if let Some(state) = promoted.get(&side.repo) {
        let changed = match &state.changed {
            Ok(_) => side_changed(state, side),
            Err(reason) => {
                blockers.push(format!("`{}`: diff is uncertain: {reason}", side.repo));
                false
            }
        };
        if state.sha.is_none() {
            blockers.push(format!(
                "`{}`: the feature branch has no revision",
                side.repo
            ));
        }
        if !selected.contains(&side.repo) {
            blockers.push(format!(
                "`{}` is promoted but left out of this delivery (--only); the contract needs it: include it in the selection",
                side.repo
            ));
        }
        return ContractParticipant {
            repo: side.repo.clone(),
            paths: side.paths.clone(),
            source: ParticipantSource::Promoted,
            sha: state.sha.clone(),
            changed,
        };
    }
    let sha = match context_sha(git, layout, manifest, &side.repo) {
        Ok(sha) => Some(sha),
        Err(reason) => {
            blockers.push(format!("`{}` cannot be context: {reason}", side.repo));
            None
        }
    };
    ContractParticipant {
        repo: side.repo.clone(),
        paths: side.paths.clone(),
        source: ParticipantSource::Context,
        sha,
        changed: false,
    }
}

/// The revision of a never-promoted participant's default checkout, when that
/// checkout is a faithful context: clean, no rebase, on the default branch,
/// and equal to `refs/remotes/origin/<default>` when that ref exists. Nothing
/// is fetched and nothing is changed.
fn context_sha(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    repo: &RepoName,
) -> Result<String, String> {
    let declared = manifest
        .repos()
        .iter()
        .find(|r| r.name() == repo)
        .ok_or("the repo is no longer declared in ivar.json")?;
    let default = declared.default_branch();
    let bare = layout.repo_bare(repo);
    let worktree = layout.repo_worktree(repo, default);
    if !matches!(git.target_state(&worktree), Ok(TargetState::Repository)) {
        return Err("the default checkout is missing; run `ivar sync`".to_owned());
    }
    if git.head_branch(&worktree).ok().as_deref() != Some(default.as_str()) {
        return Err(format!("the default checkout is not on `{default}`"));
    }
    if git.is_rebase_in_progress(&worktree).unwrap_or(true) {
        return Err("a rebase is in progress in the default checkout".to_owned());
    }
    if git.worktree_dirty(&worktree).unwrap_or(true) {
        return Err("the default checkout has uncommitted changes".to_owned());
    }
    let head = git
        .head_commit(&worktree)
        .map_err(|_| "the default checkout HEAD cannot be read".to_owned())?;
    let local = git
        .revision_commit(&bare, &format!("refs/heads/{default}"))
        .map_err(|_| format!("`refs/heads/{default}` cannot be read"))?;
    if local != head {
        return Err(format!(
            "the default checkout is not at `refs/heads/{default}`"
        ));
    }
    if let Ok(remote) = git.revision_commit(&bare, &format!("refs/remotes/origin/{default}"))
        && remote != head
    {
        return Err(format!(
            "the default checkout differs from `refs/remotes/origin/{default}`; update it first"
        ));
    }
    Ok(head)
}

/// SHA-256 of a decision or script, `None` when absent.
fn hash_file(root: &Utf8Path, path: &Utf8Path, id: &str) -> Result<Option<String>, Failure> {
    Ok(read_regular(root, path, Some(id))?.map(|bytes| hash::bytes(&bytes)))
}

/// Read a regular file under `root`, refusing a symlink on any component.
/// `Ok(None)` when it (or a parent directory) does not exist. Errors carry
/// the contract and a reason, never file content.
fn read_regular(
    root: &Utf8Path,
    path: &Utf8Path,
    contract: Option<&str>,
) -> Result<Option<Vec<u8>>, Failure> {
    let relative = path.strip_prefix(root).unwrap_or(path);
    let mut current = root.to_path_buf();
    for component in relative.components() {
        current.push(component);
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(invalid(
                    contract,
                    &format!("`{relative}` has a symbolic link on its path"),
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(_) => {
                return Err(invalid(
                    contract,
                    &format!("`{relative}` cannot be inspected"),
                ));
            }
        }
    }
    // O_NOFOLLOW closes the window between the check above and the open.
    let unreadable = || invalid(contract, &format!("`{relative}` cannot be read"));
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed())
        .open(path)
        .map_err(|_| unreadable())?;
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Err(invalid(
            contract,
            &format!("`{relative}` is not a regular file"),
        ));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(|_| unreadable())?;
    Ok(Some(bytes))
}

/// The approvals recorded in `memory.db`, or why they cannot be read.
fn read_approvals(layout: &Layout) -> Result<BTreeMap<String, String>, String> {
    approvals::read_all(layout.memory_db().as_std_path()).map_err(|error| error.to_string())
}

/// The hall-relative path approvals are keyed by for a contract's script.
fn script_rel(script: &str) -> String {
    format!(".ivar/scripts/{script}")
}

/// What stops a contract from running for want of approval: the declaration
/// and the script must both be approved for their current content.
fn approval_blockers(
    recorded: &Result<BTreeMap<String, String>, String>,
    config_sha256: &str,
    script: &str,
    script_sha256: Option<&str>,
) -> Vec<String> {
    let recorded = match recorded {
        Ok(recorded) => recorded,
        Err(_) => {
            return vec![
                "the script approvals in memory.db cannot be read, so no contract can run"
                    .to_owned(),
            ];
        }
    };
    let mut found = Vec::new();
    let mut check = |rel: &str, sha256: &str| {
        let state = approval_state(recorded.get(rel).map(String::as_str), sha256);
        if let Some(reason) = state.reason() {
            found.push(format!(
                "`{rel}` is not approved ({}): review it, then run `ivar script approve {rel}`",
                reason.as_str()
            ));
        }
    };
    check(FILE, config_sha256);
    if let Some(sha256) = script_sha256 {
        check(&script_rel(script), sha256);
    }
    found
}

/// Where each participant's checkout is: the feature branch's worktree for a
/// promoted repo, the default checkout for a context one.
pub(super) fn participant_roots(
    layout: &Layout,
    manifest: &Manifest,
    feature: &Feature,
    contracts: &[DeliveryContract],
) -> BTreeMap<RepoName, Utf8PathBuf> {
    let mut roots = BTreeMap::new();
    for side in contracts
        .iter()
        .flat_map(|contract| [&contract.producer, &contract.consumer])
    {
        let root = match side.source {
            ParticipantSource::Promoted => Some(layout.repo_worktree(&side.repo, &feature.branch)),
            ParticipantSource::Context => manifest
                .repos()
                .iter()
                .find(|declared| declared.name() == &side.repo)
                .map(|declared| layout.repo_worktree(&side.repo, declared.default_branch())),
        };
        if let Some(root) = root {
            roots.insert(side.repo.clone(), root);
        }
    }
    roots
}

/// Refuse when `ivar.contracts.json` was approved once and is now gone: a
/// deleted declaration must not silently turn the checks off.
///
/// # Errors
///
/// `deliver.contract_invalid`, with the way out: restore the file, or approve
/// an empty list.
pub(super) fn refuse_vanished_declaration(layout: &Layout) -> Result<(), Failure> {
    if read_regular(layout.root(), &layout.root().join(FILE), None)?.is_some() {
        return Ok(());
    }
    // A missing database reads as empty, so an error here means it exists but
    // cannot be read: it cannot rule out an earlier approval, so refuse.
    let reason = match read_approvals(layout) {
        Ok(recorded) if !recorded.contains_key(FILE) => return Ok(()),
        Ok(_) => {
            "the file was approved before and is gone; restore it, or approve a file with an empty `contracts` list"
        }
        Err(_) => {
            "the file is gone and the approvals database cannot be read, so an earlier approval cannot be ruled out; restore the file or repair the database"
        }
    };
    Err(invalid(None, reason)
    .fix(FixAction::safe(
        "deliver.restore_contracts",
        format!(
            "Restore `{FILE}`, or write `{{\"version\":1,\"contracts\":[]}}` there and run `ivar script approve {FILE}`."
        ),
    )))
}

/// Re-read every participant and the declaration after the scripts ran, and
/// refuse with `deliver.evidence_changed` if a triggered contract is no
/// longer what the approved preview listed.
///
/// # Errors
///
/// `deliver.evidence_changed`, or `deliver.contract_invalid` when the
/// declaration became invalid.
pub(super) fn reverify(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    feature: &Feature,
    preview: &DeliveryPreview,
) -> Result<(), Failure> {
    if preview.contracts.is_empty() {
        return Ok(());
    }
    let selected: Vec<RepoName> = preview.repos.iter().map(|repo| repo.repo.clone()).collect();
    let fresh = applicable_contracts(git, layout, manifest, feature, &selected)?;
    let mut changes = Vec::new();
    for approved in &preview.contracts {
        match fresh.iter().find(|now| now.id == approved.id) {
            Some(now) if now == approved => {}
            Some(_) => changes.push(format!(
                "contract `{}`: its participants, files or approvals changed",
                approved.id
            )),
            None => changes.push(format!("contract `{}` is no longer triggered", approved.id)),
        }
    }
    for now in &fresh {
        if !preview
            .contracts
            .iter()
            .any(|approved| approved.id == now.id)
        {
            changes.push(format!("contract `{}` is newly triggered", now.id));
        }
    }
    if changes.is_empty() {
        Ok(())
    } else {
        Err(evidence::evidence_changed(preview, &changes))
    }
}

/// The evidence a script may print: exactly two artifacts, one per role.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEvidence {
    version: u64,
    artifacts: Vec<RawArtifact>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawArtifact {
    role: ArtifactRole,
    sha256: String,
    passed: bool,
}

/// Parse a script's stdout. Empty means "judge by exit code only".
fn parse_evidence(stdout: &str) -> Result<Vec<ContractArtifact>, &'static str> {
    if stdout.trim().is_empty() {
        return Ok(Vec::new());
    }
    let raw: RawEvidence = serde_json::from_str(stdout).map_err(|_| "evidence_malformed")?;
    if raw.version != 1 || raw.artifacts.len() != 2 {
        return Err("evidence_malformed");
    }
    let [first, second] = raw.artifacts.as_slice() else {
        return Err("evidence_malformed");
    };
    if first.role == second.role {
        return Err("evidence_malformed");
    }
    let valid = |sha: &str| {
        sha.len() == 64
            && sha
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    if !valid(&first.sha256) || !valid(&second.sha256) {
        return Err("evidence_malformed");
    }
    Ok(raw
        .artifacts
        .into_iter()
        .map(|artifact| ContractArtifact {
            role: artifact.role,
            sha256: artifact.sha256,
            passed: artifact.passed,
        })
        .collect())
}

/// The refusal for a contract that did not verify: structured details for
/// the pair, never the script's own output.
fn contract_failed(
    contract: &DeliveryContract,
    reason: &str,
    exit_code: Option<i32>,
    failed_roles: &[ArtifactRole],
) -> Failure {
    let roles: Vec<&str> = failed_roles.iter().map(|role| role.as_str()).collect();
    Failure::blocked(
        "deliver.contract_failed",
        format!(
            "contract `{}` did not verify between `{}` and `{}`: {reason}; nothing was delivered",
            contract.id, contract.producer.repo, contract.consumer.repo
        ),
    )
    .expected("the approved contract script to exit 0 and report every artifact as passed")
    .actual(reason.to_owned())
    .details(serde_json::json!({
        "contract": contract.id,
        "reason": reason,
        "producer": { "repo": contract.producer.repo, "sha": contract.producer.sha },
        "consumer": { "repo": contract.consumer.repo, "sha": contract.consumer.sha },
        "script": contract.script,
        "script_sha256": contract.script_sha256,
        "exit_code": exit_code,
        "failed_roles": roles,
    }))
    .fix(FixAction::safe(
        "deliver.fix_contract",
        format!(
            "Fix the mismatch between `{}` and `{}`, then run `ivar feature deliver <feature> --preview` again.",
            contract.producer.repo, contract.consumer.repo
        ),
    ))
}

/// Run each triggered contract's approved script, in order, stopping at the
/// first failure. `roots` maps each participant repo to its checkout
/// (see [`participant_roots`]).
///
/// The script runs from an in-memory copy of the bytes that were hashed and
/// checked against the approval, written to a private temp file and run by
/// `bash` with stdin on `/dev/null` and a timeout, so the file on disk is
/// never reopened between the check and the run. The script inherits the
/// caller's environment (it needs `PATH` and git's settings).
///
/// # Errors
///
/// `deliver.contract_failed` for an unapproved or edited script, an
/// unreadable approvals database, a non-zero exit, malformed or failing
/// evidence; `deliver.evidence_changed` when a file differs from the preview.
pub(crate) fn run_contracts(
    layout: &Layout,
    contracts: &[DeliveryContract],
    roots: &BTreeMap<RepoName, Utf8PathBuf>,
) -> Result<Vec<ContractResult>, Failure> {
    if contracts.is_empty() {
        return Ok(Vec::new());
    }
    let Ok(recorded) = read_approvals(layout) else {
        return Err(contracts.first().map_or_else(
            || invalid(None, "the approvals cannot be read"),
            |first| contract_failed(first, "approvals_unreadable", None, &[]),
        ));
    };
    let config = read_regular(layout.root(), &layout.root().join(FILE), None)?
        .ok_or_else(|| invalid(None, "the file is gone"))?;
    let config_sha256 = hash::bytes(&config);

    let mut results = Vec::with_capacity(contracts.len());
    for contract in contracts {
        results.push(run_one(layout, contract, &recorded, &config_sha256, roots)?);
    }
    Ok(results)
}

/// The script's text and hash, once the declaration and the script both
/// match the preview and their approvals. These bytes are what runs.
fn approved_script(
    layout: &Layout,
    contract: &DeliveryContract,
    recorded: &BTreeMap<String, String>,
    config_sha256: &str,
) -> Result<(String, String), Failure> {
    let fail = |reason: &str| contract_failed(contract, reason, None, &[]);
    let changed = |what: &str| {
        Failure::blocked(
            "deliver.evidence_changed",
            format!(
                "contract `{}`: {what} changed since the approved preview",
                contract.id
            ),
        )
        .expected("the files the preview approved")
        .actual(format!("{what} differs"))
        .fix(FixAction::safe(
            "deliver.re_preview",
            "Run `ivar feature deliver <feature> --preview` again and apply with the new fingerprint.",
        ))
    };
    if config_sha256 != contract.config_sha256 {
        return Err(changed("the contracts declaration"));
    }
    if approval_state(recorded.get(FILE).map(String::as_str), config_sha256)
        .reason()
        .is_some()
    {
        return Err(fail("declaration_not_approved"));
    }
    let script_path = layout.hall_scripts().join(&contract.script);
    let bytes = read_regular(layout.root(), &script_path, Some(&contract.id))?
        .ok_or_else(|| fail("script_missing"))?;
    let script_sha256 = hash::bytes(&bytes);
    if contract.script_sha256.as_deref() != Some(script_sha256.as_str()) {
        return Err(changed("the script"));
    }
    if approval_state(
        recorded
            .get(&script_rel(&contract.script))
            .map(String::as_str),
        &script_sha256,
    )
    .reason()
    .is_some()
    {
        return Err(fail("script_not_approved"));
    }
    let text = String::from_utf8(bytes).map_err(|_| fail("script_not_utf8"))?;
    match parse(&contract.script, &text) {
        Ok(script) if script.kind == ScriptKind::Shell => {}
        Ok(_) => return Err(fail("script_not_shell")),
        Err(_) => return Err(fail("script_header_invalid")),
    }
    Ok((text, script_sha256))
}

/// How long one contract script may run before it is killed and the
/// delivery blocked.
const SCRIPT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

/// Write `bytes` to a new file readable only by the owner.
fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)
}

fn run_one(
    layout: &Layout,
    contract: &DeliveryContract,
    recorded: &BTreeMap<String, String>,
    config_sha256: &str,
    roots: &BTreeMap<RepoName, Utf8PathBuf>,
) -> Result<ContractResult, Failure> {
    let (text, script_sha256) = approved_script(layout, contract, recorded, config_sha256)?;
    let fail = |reason: &str| contract_failed(contract, reason, None, &[]);
    let (Some(producer_sha), Some(consumer_sha)) =
        (contract.producer.sha.clone(), contract.consumer.sha.clone())
    else {
        return Err(fail("participant_revision_unknown"));
    };
    let (Some(producer_root), Some(consumer_root)) = (
        roots.get(&contract.producer.repo),
        roots.get(&contract.consumer.repo),
    ) else {
        return Err(fail("participant_checkout_unknown"));
    };

    // The approved bytes go to a private (0600) file in a private directory,
    // so the script's own stdin is `/dev/null` and a script that reads stdin
    // cannot consume its own source.
    let scratch = tempfile::tempdir().map_err(|_| fail("script_not_started"))?;
    let script_file = scratch.path().join("contract.sh");
    write_private(&script_file, text.as_bytes()).map_err(|_| fail("script_not_started"))?;
    let script_arg = script_file.to_string_lossy().into_owned();

    let command = proc::Command::new("bash")
        .args(["--noprofile", "--norc", "--"])
        .arg(script_arg)
        .arg(producer_root.as_str())
        .arg(consumer_root.as_str())
        .arg(producer_sha.as_str())
        .arg(consumer_sha.as_str())
        .env("BASH_ENV", "")
        .cwd(consumer_root.clone());
    let output = proc::capture_with_timeout(&command, SCRIPT_TIMEOUT)
        .map_err(|_| fail("script_not_started"))?
        .ok_or_else(|| fail("script_timed_out"))?;
    let evidence = parse_evidence(&output.stdout);
    let failed_roles: Vec<ArtifactRole> = evidence
        .as_ref()
        .map(|artifacts| {
            artifacts
                .iter()
                .filter(|artifact| !artifact.passed)
                .map(|artifact| artifact.role)
                .collect()
        })
        .unwrap_or_default();
    if output.code != Some(0) {
        return Err(contract_failed(
            contract,
            "script_exit_nonzero",
            output.code,
            &failed_roles,
        ));
    }
    let artifacts = match evidence {
        // By design a script that prints nothing is judged by its exit code
        // alone (it is approved code, and `|| true` is its author's choice).
        Ok(artifacts) => artifacts,
        Err(reason) => return Err(contract_failed(contract, reason, output.code, &[])),
    };
    if !failed_roles.is_empty() {
        return Err(contract_failed(
            contract,
            "artifact_failed",
            output.code,
            &failed_roles,
        ));
    }
    Ok(ContractResult {
        id: contract.id.clone(),
        producer_sha,
        consumer_sha,
        config_sha256: config_sha256.to_owned(),
        decision_sha256: contract.decision_sha256.clone(),
        script_sha256,
        exit_code: 0,
        artifacts,
    })
}
