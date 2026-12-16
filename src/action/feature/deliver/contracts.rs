//! The cross-repo contracts a delivery preview lists: which declared
//! contracts the feature's diff triggers, who participates, and what blocks.
//!
//! The preview only reads. It never runs a contract's script and never
//! fetches or changes a checkout; executing the verification is a later step.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Read};
use std::os::unix::fs::OpenOptionsExt;

use camino::{Utf8Path, Utf8PathBuf};

use crate::domain::contract::{
    ContractParticipant, ContractSide, DeliveryContract, ParticipantSource, invalid,
    parse_contracts,
};
use crate::domain::feature::{DeliveryRepo, Feature};
use crate::domain::name::RepoName;
use crate::error::Failure;
use crate::git::{Git, TargetState};
use crate::infra::hash;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

use super::super::base;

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
                "script `{}` has not run: the preview never executes commands",
                contract.script
            )],
            blockers,
        });
    }
    Ok(triggered)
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
