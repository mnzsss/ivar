use super::*;

pub(super) use crate::action::feature::create::{CreateInput, create as create_action};
pub(super) use crate::action::feature::promote::{self, PromoteInput};
pub(super) use crate::action::hall::{self, InitInput};
use crate::action::memory::events::{MemoryEventScope, record_memory_event};
pub(super) use crate::domain::feature::{DeliveryAction, DeliveryRepo, DraftAction};
pub(super) use crate::domain::name::{BranchName, HallName, RepoName};
pub(super) use crate::domain::observation::SourceEvent;
pub(super) use crate::domain::provider::Provider;
pub(super) use crate::error::{Failure, Report, Status, WriteHuman};
pub(super) use crate::git::Git;
pub(super) use crate::infra::proc::redirect_on_this_thread;
pub(super) use crate::store::layout::Layout;
pub(super) use crate::store::manifest::{Manifest, Providers, Repo};
pub(super) use crate::test_support::{
    FakeGh, fake_gh_command, fake_gh_on_this_thread, git, hall_root, seeded_repo,
};
pub(super) use camino::{Utf8Path, Utf8PathBuf};

pub(super) fn approve_through_plan(root: &Utf8PathBuf) {
    approve_plan_gates(root);
    record_memory_review(root, "checkout", serde_json::json!({}));
}

/// Records `memory.reviewed` for `feature` and drains it, as the
/// `memory_review` tool leaves it.
pub(super) fn record_memory_review(root: &Utf8Path, feature: &str, heads: serde_json::Value) {
    record_memory(
        root,
        feature,
        SourceEvent::MemoryReviewed,
        serde_json::json!({ "heads": heads }),
    );
}

pub(super) fn record_memory(
    root: &Utf8Path,
    feature: &str,
    event: SourceEvent,
    body: serde_json::Value,
) {
    let layout = Layout::at(root.to_path_buf());
    let scope = MemoryEventScope {
        session_id: "fixture-session".to_owned(),
        feature: feature.to_owned(),
        parent_feature: String::new(),
    };
    record_memory_event(&layout, &scope, event, &body).unwrap();
    crate::action::memory::drain::drain(&layout).unwrap();
}

pub(super) fn approve_plan_gates(root: &Utf8PathBuf) {
    let ctx = Ctx::new(root.clone());
    crate::action::plan::create::create(
        &ctx,
        crate::action::plan::create::CreateInput {
            feature: "checkout".to_owned(),
            artifacts: Vec::new(),
        },
    )
    .unwrap();
    for gate in ["requirements", "analysis", "plan"] {
        crate::action::plan::approve::approve(
            &ctx,
            crate::action::plan::approve::ApproveInput {
                feature: "checkout".to_owned(),
                gate: gate.to_owned(),
            },
        )
        .unwrap();
    }
}

/// A hall with `repos` declared and promoted onto `checkout`, each with one
/// commit of work. Built once per repo list and copied into each test.
pub(super) fn hall_with_promoted(repos: &[&str]) -> (tempfile::TempDir, Utf8PathBuf) {
    crate::test_support::copied_hall(&format!("deliver:{}", repos.join(",")), || {
        hall_with_promoted_on(repos, None, |_| {})
    })
}

/// [`hall_with_promoted`], with `checkout` cut from `base` and each origin
/// shaped by `prepare_origin` before the hall clones it.
pub(super) fn hall_with_promoted_on(
    repos: &[&str],
    base: Option<&str>,
    prepare_origin: impl Fn(&Utf8Path),
) -> (tempfile::TempDir, Utf8PathBuf) {
    hall_with(repos, base, prepare_origin, |repo| repo)
}

/// One repo `name` stored inside the hall's own remote, as `ivar repo
/// create` leaves a local repo: declared with `ref_prefix: repos/<name>/`,
/// its origin carrying `repos/<name>/main` beside the hall's own `main`.
pub(super) fn hall_with_prefixed_promoted(name: &str) -> (tempfile::TempDir, Utf8PathBuf) {
    let prefixed_main = format!("repos/{name}/main");
    hall_with(
        &[name],
        None,
        |origin| git(origin, &["branch", prefixed_main.as_str()]),
        |repo| repo.with_ref_prefix(format!("repos/{name}/")),
    )
}

fn hall_with(
    repos: &[&str],
    base: Option<&str>,
    prepare_origin: impl Fn(&Utf8Path),
    declare: impl Fn(Repo) -> Repo,
) -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = hall_root();
    let ctx = Ctx::new(root.clone());
    hall::init(
        &ctx,
        &InitInput {
            path: Utf8PathBuf::from("."),
            name: Some("acme".to_owned()),
            provider: None,
            git: false,
            origin: None,
        },
    )
    .unwrap();

    let origins = root.parent().unwrap().join("origins");
    let declared: Vec<Repo> = repos
        .iter()
        .map(|name| {
            let origin = seeded_repo(&origins.join(name), "main");
            prepare_origin(&origin);
            declare(Repo::new(
                RepoName::new(*name).unwrap(),
                origin.as_str(),
                BranchName::new("main").unwrap(),
            ))
        })
        .collect();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(vec![Provider::ClaudeCode], Provider::ClaudeCode),
        declared,
    )
    .unwrap();
    Manifest::write(&layout, &manifest).unwrap();

    create_action(
        &ctx,
        CreateInput {
            name: "checkout".to_owned(),
            branch: None,
            base: base.map(str::to_owned),
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();

    let branch = BranchName::new("checkout").unwrap();
    for name in repos {
        promote::promote(
            &ctx,
            PromoteInput {
                feature: "checkout".to_owned(),
                repo: (*name).to_owned(),
                base: None,
            },
        )
        .unwrap();
        let worktree = layout.repo_worktree(&RepoName::new(*name).unwrap(), &branch);
        std::fs::write(worktree.join("work.md"), "work\n").unwrap();
        git(&worktree, &["add", "work.md"]);
        git(&worktree, &["commit", "-m", "work"]);
    }

    (guard, root)
}

pub(super) fn preview_input(feature: &str) -> DeliverInput {
    DeliverInput {
        feature: feature.to_owned(),
        preview: true,
        land: false,
        fingerprint: None,
        global_metadata: PullRequestMetadata::default(),
        repo_overrides: Vec::new(),
        only: Vec::new(),
        skip_memory_review: None,
        no_plan: None,
    }
}

/// `checkout`'s preview input carrying the global `--name`, `--body` and
/// `--draft` values.
pub(super) fn metadata_input(
    title: Option<&str>,
    body: Option<&str>,
    draft: Option<bool>,
) -> DeliverInput {
    DeliverInput {
        global_metadata: PullRequestMetadata {
            title: title.map(str::to_owned),
            body: body.map(str::to_owned),
            draft,
        },
        ..preview_input("checkout")
    }
}

pub(super) fn apply_input(feature: &str, fingerprint: &str) -> DeliverInput {
    DeliverInput {
        feature: feature.to_owned(),
        preview: false,
        land: false,
        fingerprint: Some(fingerprint.to_owned()),
        global_metadata: PullRequestMetadata::default(),
        repo_overrides: Vec::new(),
        only: Vec::new(),
        skip_memory_review: None,
        no_plan: None,
    }
}

pub(super) fn land_preview_input(feature: &str) -> DeliverInput {
    DeliverInput {
        feature: feature.to_owned(),
        preview: true,
        land: true,
        fingerprint: None,
        global_metadata: PullRequestMetadata::default(),
        repo_overrides: Vec::new(),
        only: Vec::new(),
        skip_memory_review: None,
        no_plan: None,
    }
}

pub(super) fn remote_ref(origin: &str, branch: &str) -> Option<String> {
    let output = std::process::Command::new("git")
        .args(["ls-remote", origin, &format!("refs/heads/{branch}")])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "ls-remote failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    if stdout.trim().is_empty() {
        None
    } else {
        Some(stdout.trim().to_owned())
    }
}

pub(super) fn origin_of(root: &Utf8Path, repo: &str) -> String {
    let layout = Layout::at(root.to_path_buf());
    Manifest::read(&layout)
        .unwrap()
        .unwrap()
        .repos()
        .iter()
        .find(|declared| declared.name().as_str() == repo)
        .unwrap()
        .url()
        .to_owned()
}

/// Like `test_support::git`, but hands back stdout. The empty `core.hooksPath`
/// is the same scaffolding opt-out and carries the same caveat: this builds the
/// arrangement a test starts from, so it must not be used to assert protection.
pub(super) fn git_stdout(cwd: &Utf8Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(["-c", "user.name=ivar tests"])
        .args(["-c", "user.email=tests@ivar.invalid"])
        .args(["-c", "commit.gpgsign=false"])
        .args(["-c", "core.hooksPath="])
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "git {} failed in {cwd}: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

pub(super) fn snapshot_all_worktrees(root: &Utf8Path) -> Vec<(Utf8PathBuf, String)> {
    let layout = Layout::at(root);
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let mut snapshots = Vec::new();
    for repo in manifest.repos() {
        let worktree = layout.repo_worktree(repo.name(), repo.default_branch());
        if worktree.exists() {
            let sha = git_stdout(&worktree, &["rev-parse", "HEAD"])
                .trim()
                .to_owned();
            snapshots.push((worktree, sha));
        }
    }
    snapshots.sort_by(|a, b| a.0.cmp(&b.0));
    snapshots
}

pub(super) fn delivery_repo(name: &str, dependencies: Vec<&str>) -> DeliveryRepo {
    DeliveryRepo {
        repo: RepoName::new(name).unwrap(),
        local_branch: BranchName::new("checkout").unwrap(),
        source_sha: Some("a".repeat(40)),
        checks_fingerprint: "checks".to_owned(),
        remote: "git@example.com:acme/api.git".to_owned(),
        ref_prefix: None,
        push_refspec: "checkout:refs/heads/checkout".to_owned(),
        action: DeliveryAction::PushOnly,
        base_branch: BranchName::new("main").unwrap(),
        dependencies: dependencies
            .into_iter()
            .map(|dep| RepoName::new(dep).unwrap())
            .collect(),
        blockers: Vec::new(),
        pending: Vec::new(),
        pr_url: None,
        default_branch: None,
        ff_possible: None,
        remote_default_tip: None,
        replaces_remote_tip: None,
        pr_title: None,
        pr_body: None,
        draft: None,
        merged_pr: None,
    }
}

pub(super) fn child_of_checkout(root: &Utf8PathBuf, name: &str) {
    let layout = Layout::at(root.clone());
    let mut child = crate::domain::feature::Feature::new(
        crate::domain::name::FeatureName::new(name).unwrap(),
        BranchName::new(name).unwrap(),
    );
    child.parent = Some(crate::domain::name::FeatureName::new("checkout").unwrap());
    child.write(&layout).unwrap();
}

/// An origin with a `develop` branch one commit past `main`, merged back
/// into `main` first when `merge_develop_into_main` — the base fixture the
/// base-verdict tests cut `checkout` from.
pub(super) fn with_develop_base(merge_develop_into_main: bool) -> impl Fn(&Utf8Path) {
    move |origin| {
        git(origin, &["checkout", "-b", "develop"]);
        std::fs::write(origin.join("develop-only.txt"), "develop\n").unwrap();
        git(origin, &["add", "develop-only.txt"]);
        git(origin, &["commit", "-m", "develop work"]);
        git(origin, &["checkout", "main"]);
        if merge_develop_into_main {
            git(
                origin,
                &["merge", "--no-ff", "-m", "merge develop", "develop"],
            );
        }
    }
}

/// Point every declared repo at `https://github.com/acme/<repo>.git` — the
/// only kind of URL that gets a PR — and keep its origin reachable through a
/// repo-local `insteadOf` in its bare clone, where every remote git call
/// deliver makes runs (`--git-dir <bare>`). A process-wide rewrite would leak
/// into tests running on other threads.
pub(super) fn as_github_remotes(root: &Utf8Path) {
    rewrite_to_github(root, str::to_owned);
}

/// [`as_github_remotes`], but the rewrite lands on a path that does not
/// exist: a remote that never answers, without touching the network.
pub(super) fn as_unreachable_github_remote(root: &Utf8Path) {
    let missing = root.join("no-such-origin");
    rewrite_to_github(root, |_| missing.to_string());
}

fn rewrite_to_github(root: &Utf8Path, reach: impl Fn(&str) -> String) {
    let layout = Layout::at(root.to_path_buf());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let repos = manifest
        .repos()
        .iter()
        .map(|repo| {
            let url = format!("https://github.com/acme/{}.git", repo.name().as_str());
            let key = format!("url.{}.insteadOf", reach(repo.url()));
            git(&layout.repo_bare(repo.name()), &["config", &key, &url]);
            Repo::new(repo.name().clone(), url, repo.default_branch().clone())
        })
        .collect();
    let manifest =
        Manifest::new(manifest.name().clone(), manifest.providers().clone(), repos).unwrap();
    Manifest::write(&layout, &manifest).unwrap();
}

/// A promoted, plan-approved hall whose repos point at GitHub, with the fake
/// `gh` installed but not yet redirected: the caller holds that guard.
pub(super) fn on_github(repos: &[&str]) -> (tempfile::TempDir, Utf8PathBuf, FakeGh) {
    let (guard, root) = hall_with_promoted(repos);
    approve_through_plan(&root);
    let fake = FakeGh::install(&root);
    as_github_remotes(&root);
    (guard, root, fake)
}

/// The `--preview --json` document for `input`.
pub(super) fn preview_json(root: &Utf8Path, input: DeliverInput) -> serde_json::Value {
    let report = deliver(
        &Ctx::new(root.to_path_buf()),
        DeliverInput {
            preview: true,
            ..input
        },
    )
    .unwrap();
    serde_json::to_value(&report).unwrap()
}

/// Preview, then apply with that preview's fingerprint and the same input.
pub(super) fn apply_report(root: &Utf8Path, input: DeliverInput) -> Report<DeliverOutcome> {
    let fingerprint = preview_json(root, input.clone())["preview"]["fingerprint"]
        .as_str()
        .unwrap()
        .to_owned();
    deliver(
        &Ctx::new(root.to_path_buf()),
        DeliverInput {
            preview: false,
            fingerprint: Some(fingerprint),
            ..input
        },
    )
    .unwrap()
}

/// The apply `--json` document of a run the CLI would exit `0` from.
pub(super) fn deliver_json(root: &Utf8Path, input: DeliverInput) -> serde_json::Value {
    let report = apply_report(root, input);
    assert!(
        report.is_clean(),
        "unexpected warnings: {:?}",
        report.warnings
    );
    serde_json::to_value(&report).unwrap()
}

/// The apply `--json` document of a run the CLI would exit `1` from.
pub(super) fn deliver_json_expecting_warnings(
    root: &Utf8Path,
    input: DeliverInput,
) -> serde_json::Value {
    let report = apply_report(root, input);
    assert!(!report.is_clean(), "expected warnings, got a clean report");
    serde_json::to_value(&report).unwrap()
}

/// What the CLI prints on stderr for `failure`, without colour.
pub(super) fn failure_text(failure: &Failure) -> String {
    let mut out = Vec::new();
    failure.write_human(&mut out).unwrap();
    anstream::adapter::strip_str(&String::from_utf8(out).unwrap()).to_string()
}

/// Upstream gains `upstream.txt`; the bare learns the new tip only through
/// `refs/remotes/origin/main` and the feature is rebased onto it, so the
/// local `main` stays behind — what `feature rebase` leaves.
pub(super) fn rebase_onto_newer_remote_tip(
    root: &Utf8Path,
    layout_bare: &Utf8Path,
    worktree: &Utf8Path,
) {
    rebase_onto_newer_remote_tip_with_message(root, layout_bare, worktree, "upstream");
}

pub(super) fn rebase_onto_newer_remote_tip_with_message(
    root: &Utf8Path,
    layout_bare: &Utf8Path,
    worktree: &Utf8Path,
    message: &str,
) {
    let origin = Utf8PathBuf::from(origin_of(root, "api"));
    std::fs::write(origin.join("upstream.txt"), "up\n").unwrap();
    git(&origin, &["add", "upstream.txt"]);
    git(&origin, &["commit", "-m", message]);
    git(
        layout_bare,
        &["fetch", origin.as_str(), "+main:refs/remotes/origin/main"],
    );
    git(worktree, &["rebase", "refs/remotes/origin/main"]);
}

/// An approved, reviewed preview summary over `repos`, for fingerprint tests.
pub(super) fn summary(
    feature: &FeatureName,
    mode: DeliveryMode,
    repos: &[DeliveryRepo],
) -> DeliveryPreview {
    DeliveryPreview {
        feature: feature.clone(),
        mode,
        plan_gate: GateState::Approved,
        plan_identity: Some("plan".to_owned()),
        repos: repos.to_vec(),
        tree_blockers: Vec::new(),
        memory_review: MemoryReviewGate::Reviewed,
        run: Default::default(),
        contracts: Vec::new(),
        fingerprint: String::new(),
    }
}
