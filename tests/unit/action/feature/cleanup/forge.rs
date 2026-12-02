use super::*;
use crate::test_support::{FakeGh, RecordingSink, fake_gh_on_this_thread};
use camino::Utf8Path;

#[test]
fn a_merged_pull_request_for_the_local_head_is_read_as_delivered() {
    let answer = read_forge_answer(&[pull_request("MERGED", Some("abc"))], &|head| {
        head == "abc"
    });

    assert_eq!(answer, ForgeDelivery::Merged);
}

#[test]
fn a_merged_pull_request_for_another_head_is_read_as_a_different_merge() {
    let answer = read_forge_answer(&[pull_request("MERGED", Some("other"))], &|head| {
        head == "abc"
    });

    assert_eq!(answer, ForgeDelivery::MergedOtherHead { number: 7 });
}

#[test]
fn an_open_pull_request_is_read_as_not_merged() {
    let answer = read_forge_answer(&[pull_request("OPEN", Some("abc"))], &|head| head == "abc");

    assert_eq!(
        answer,
        ForgeDelivery::NotMerged {
            number: 7,
            state: "OPEN".to_owned(),
        }
    );
}

#[test]
fn an_empty_pull_request_list_is_read_as_no_pull_request() {
    assert_eq!(
        read_forge_answer(&[], &|head| head == "abc"),
        ForgeDelivery::NoPullRequest
    );
}

#[test]
fn the_merged_pull_request_for_the_local_head_wins_over_an_earlier_record() {
    let answer = read_forge_answer(
        &[
            pull_request("CLOSED", Some("other")),
            pull_request("MERGED", Some("abc")),
        ],
        &|head| head == "abc",
    );

    assert_eq!(answer, ForgeDelivery::Merged);
}

#[test]
fn a_repo_with_nothing_ahead_never_asks_the_forge() {
    let (_guard, root) = hall_with_feature(&["api"], None);
    let layout = Layout::at(root.clone());
    let manifest = read_manifest(&layout).unwrap();
    let feature = Feature::read(&layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();

    let previewed = preview_cleanup(&git::System, &layout, &manifest, &feature, None).unwrap();

    assert!(previewed.preview.repos[0].is_delivered);
    assert!(
        !previewed.forge_consulted,
        "local git proved delivery, so no forge answer may be recorded"
    );
}

#[test]
fn preview_and_cleanup_follow_a_worktree_whose_dir_differs_from_the_branch() {
    let (_guard, root) = hall_with_feature(&["api"], None);
    let bare = root.join(".ivar/repos/api/.bare");
    let moved = root.join(".ivar/repos/api/elsewhere");
    git::System
        .move_worktree(&bare, &root.join(".ivar/repos/api/checkout"), &moved)
        .unwrap();

    let preview = run_preview(&root);

    assert_eq!(preview.paths_to_remove[0], moved);
    assert!(preview.repos[0].worktree_exists);
}

#[test]
fn only_a_pull_request_merged_at_the_exact_head_is_a_merged_observation() {
    let prs = [
        pull_request("OPEN", Some("abc")),
        pull_request("MERGED", Some("other")),
        pull_request("MERGED", Some("abc")),
    ];
    let found = merged_pull_request(&prs, &|head| head == "abc").expect("the merged head matches");
    assert_eq!(found.head_oid.as_deref(), Some("abc"));
    assert!(merged_pull_request(&prs[..2], &|head| head == "abc").is_none());
}

const PR_URL: &str = "https://github.com/acme/api/pull/7";

fn head_of(dir: &Utf8Path) -> String {
    let out = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(dir)
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// A feature with one local commit `L`, a merged PR, and a forge-made merge
/// commit `M` of `main` over `L` that exists only in the origin.
struct ForgeMerge {
    _guard: tempfile::TempDir,
    root: Utf8PathBuf,
    bare: Utf8PathBuf,
    worktree: Utf8PathBuf,
    fake: FakeGh,
    merge: String,
}

fn forge_merged_over_the_local_head() -> ForgeMerge {
    let (guard, root) = hall_with_feature(&["api"], None);
    let layout = Layout::at(root.clone());
    let api = RepoName::new("api").unwrap();
    let bare = layout.repo_bare(&api);
    let worktree = layout.repo_worktree(&api, &BranchName::new("checkout").unwrap());
    fs::write_text(&worktree.join("work.md"), "work\n").unwrap();
    test_git(&worktree, &["add", "work.md"]);
    test_git(&worktree, &["commit", "-m", "work"]);

    let origin = root.parent().unwrap().join("origins").join("api");
    test_git(&origin, &["fetch", bare.as_str(), "checkout:forge-feature"]);
    fs::write_text(&origin.join("other.md"), "other\n").unwrap();
    test_git(&origin, &["add", "other.md"]);
    test_git(&origin, &["commit", "-m", "main moved"]);
    test_git(
        &origin,
        &["merge", "--no-ff", "forge-feature", "-m", "Update branch"],
    );
    let merge = head_of(&origin);

    let fake = FakeGh::install(&root);
    fake.set_existing_pr(&bare, "checkout", PR_URL, "main", "MERGED");
    fake.set_pr_head(PR_URL, &merge);
    ForgeMerge {
        _guard: guard,
        root,
        bare,
        worktree,
        fake,
        merge,
    }
}

fn the_api_repo(root: &Utf8PathBuf) -> crate::domain::feature::CleanupRepo {
    run_preview(root).repos.remove(0)
}

#[test]
fn a_pull_request_merged_over_the_local_head_is_delivered_after_fetching_it() {
    let fixture = forge_merged_over_the_local_head();
    let _gh = fake_gh_on_this_thread(&fixture.fake);
    assert!(
        git::System
            .is_ancestor(&fixture.bare, "checkout", &fixture.merge)
            .is_err()
    );

    let repo = the_api_repo(&fixture.root);

    assert!(repo.is_delivered, "{repo:?}");
    assert!(
        git::System
            .is_ancestor(&fixture.bare, "checkout", &fixture.merge)
            .unwrap()
    );
}

#[test]
fn a_pull_request_merged_over_the_local_head_is_delivered_when_the_head_is_already_local() {
    let fixture = forge_merged_over_the_local_head();
    let _gh = fake_gh_on_this_thread(&fixture.fake);
    git::System
        .fetch_commit(&fixture.bare, &fixture.merge)
        .unwrap();

    assert!(the_api_repo(&fixture.root).is_delivered);
}

#[test]
fn local_commits_made_after_the_merge_keep_the_repo_blocked() {
    let fixture = forge_merged_over_the_local_head();
    let _gh = fake_gh_on_this_thread(&fixture.fake);
    fs::write_text(&fixture.worktree.join("later.md"), "later\n").unwrap();
    test_git(&fixture.worktree, &["add", "later.md"]);
    test_git(&fixture.worktree, &["commit", "-m", "later"]);

    assert!(!the_api_repo(&fixture.root).is_delivered);
}

#[test]
fn a_merged_head_that_cannot_be_fetched_keeps_the_repo_blocked() {
    let fixture = forge_merged_over_the_local_head();
    let _gh = fake_gh_on_this_thread(&fixture.fake);
    fixture
        .fake
        .set_pr_head(PR_URL, "0123456789abcdef0123456789abcdef01234567");

    assert!(!the_api_repo(&fixture.root).is_delivered);
}

#[test]
fn applying_cleanup_after_a_forge_merge_emits_merged_then_cleaned() {
    let fixture = forge_merged_over_the_local_head();
    let _gh = fake_gh_on_this_thread(&fixture.fake);
    let sink = std::sync::Arc::new(RecordingSink::default());
    let ctx = Ctx::new(fixture.root.clone()).with_delivery_events(sink.clone());

    apply_with_approved_record_in(&ctx, &fixture.root);

    let records = sink.records();
    let sources: Vec<_> = records
        .iter()
        .map(|r| r.event.source_event().as_str())
        .collect();
    assert_eq!(sources, vec!["delivery.merged", "delivery.cleaned"]);
}

#[test]
fn fetching_a_commit_id_that_is_not_hex_is_refused() {
    let fixture = forge_merged_over_the_local_head();
    assert!(matches!(
        git::System.fetch_commit(&fixture.bare, "--upload-pack=x"),
        Err(git::Error::Refused { .. })
    ));
}

#[test]
fn a_genuine_non_ancestor_is_false_not_refused() {
    let fixture = forge_merged_over_the_local_head();
    git::System
        .fetch_commit(&fixture.bare, &fixture.merge)
        .unwrap();
    assert!(matches!(
        git::System.is_ancestor(&fixture.bare, &fixture.merge, "checkout"),
        Ok(false)
    ));
}
