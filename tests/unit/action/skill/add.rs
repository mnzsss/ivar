#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::action::confirm::{SelectOption, fixed_select};
use crate::infra::fs;

#[test]
fn discovery_scans_fixture_directory_for_candidate_skills() {
    let temp = fs::TempDir::new().unwrap();
    let repo_root = temp.path().join("my-repo-12345");
    let foo_dir = repo_root.join("skills/foo");
    let bar_dir = repo_root.join("skills/bar");

    fs::ensure_dir(&foo_dir).unwrap();
    fs::ensure_dir(&bar_dir).unwrap();

    fs::write_text(
        &foo_dir.join("SKILL.md"),
        "---\nname: foo\ndescription: Foo skill\n---\nbody\n",
    )
    .unwrap();

    fs::write_text(
        &bar_dir.join("SKILL.md"),
        "---\nname: bar\ndescription: Bar skill\n---\nbody\n",
    )
    .unwrap();

    let candidates = discover_candidates(temp.path(), "owner/repo").unwrap();
    assert_eq!(candidates.len(), 2);

    let foo_cand = candidates.iter().find(|c| c.id == "foo").unwrap();
    assert_eq!(foo_cand.path, "skills/foo");
    assert_eq!(foo_cand.description.as_deref(), Some("Foo skill"));

    let bar_cand = candidates.iter().find(|c| c.id == "bar").unwrap();
    assert_eq!(bar_cand.path, "skills/bar");
    assert_eq!(bar_cand.description.as_deref(), Some("Bar skill"));
}

#[test]
fn a_skill_at_the_root_is_named_by_its_header_or_its_repository() {
    for (header, repo, id) in [
        (
            "---\nname: humanizer\n---\n",
            "blader/text-tools",
            "humanizer",
        ),
        (
            "---\nname: humanizer\ndescription: Use when: asked\n---\n",
            "blader/text-tools",
            "humanizer",
        ),
        (
            "---\nname: The Humanizer\n---\n",
            "blader/text-tools",
            "text-tools",
        ),
        (
            "---\nname: ../humanizer\n---\n",
            "blader/text-tools",
            "text-tools",
        ),
        ("no header\n", "blader/Text_Tools.md", "text-tools-md"),
        ("no header\n", "blader/.text-tools", "text-tools"),
    ] {
        let temp = fs::TempDir::new().unwrap();
        let root = temp.path().join("blader-text-tools-772ddef");
        fs::ensure_dir(&root).unwrap();
        fs::write_text(&root.join("SKILL.md"), header).unwrap();

        let found = discover_candidates(temp.path(), repo).unwrap();

        assert_eq!(ids(&found), [id], "{header} {repo}");
        assert_eq!(found[0].path, "");
    }
}

#[test]
fn selection_seam_with_fixed_selects_chosen_index() {
    let options = vec![
        SelectOption {
            id: "alpha".to_owned(),
            description: Some("Alpha".to_owned()),
            path_if_any: "skills/alpha".to_owned(),
        },
        SelectOption {
            id: "beta".to_owned(),
            description: Some("Beta".to_owned()),
            path_if_any: "skills/beta".to_owned(),
        },
    ];

    let confirmer = fixed_select(true, vec![1]);
    let chosen = confirmer.select_many("Select skill", &options).unwrap();
    assert_eq!(chosen, vec![1]);
}

#[test]
fn in_candidate_duplicate_id_refusal() {
    let temp = fs::TempDir::new().unwrap();
    let repo_root = temp.path().join("my-repo-12345");
    let a_foo = repo_root.join("dir_a/foo");
    let b_foo = repo_root.join("dir_b/foo");

    fs::ensure_dir(&a_foo).unwrap();
    fs::ensure_dir(&b_foo).unwrap();

    fs::write_text(&a_foo.join("SKILL.md"), "---\nname: foo\n---\nbody\n").unwrap();
    fs::write_text(&b_foo.join("SKILL.md"), "---\nname: foo\n---\nbody\n").unwrap();

    let candidates = discover_candidates(temp.path(), "owner/repo").unwrap();
    assert_eq!(candidates.len(), 2);
    assert_eq!(candidates[0].id, "foo");
    assert_eq!(candidates[1].id, "foo");
}

fn candidate(id: &str) -> CandidateSkill {
    CandidateSkill {
        id: id.to_owned(),
        path: format!("skills/{id}"),
        description: None,
        dir: Utf8PathBuf::from(format!("/tmp/{id}")),
        repo_root: Utf8PathBuf::from("/tmp"),
        categories: Vec::new(),
    }
}

fn candidate_at(path: &str) -> CandidateSkill {
    let id = path.rsplit('/').next().unwrap();
    CandidateSkill {
        path: path.to_owned(),
        ..candidate(id)
    }
}

fn ext_at(path: &str) -> ExternalRef {
    ExternalRef {
        repo: "owner/repo".to_owned(),
        path: path.to_owned(),
        git_ref: String::new(),
        sha: None,
        categories: Vec::new(),
    }
}

fn selected_paths(path: &str, candidates: Vec<CandidateSkill>) -> Vec<String> {
    select_candidates(&ext_at(path), candidates)
        .unwrap()
        .into_iter()
        .map(|c| c.path)
        .collect()
}

fn fixture_candidates() -> Vec<CandidateSkill> {
    vec![
        candidate_at("skills/core-skills/aws-cdk"),
        candidate_at("skills/core-skills/aws-auth"),
        candidate_at("skills-extra/other"),
        candidate_at("plugins/aws-agents/skills/agents-build"),
    ]
}

#[test]
fn path_naming_a_folder_selects_every_skill_beneath_it() {
    assert_eq!(
        selected_paths("skills", fixture_candidates()),
        ["skills/core-skills/aws-cdk", "skills/core-skills/aws-auth"]
    );
}

#[test]
fn path_naming_a_skill_selects_only_that_skill() {
    assert_eq!(
        selected_paths("skills/core-skills/aws-cdk", fixture_candidates()),
        ["skills/core-skills/aws-cdk"]
    );
}

#[test]
fn path_matching_no_folder_is_still_refused() {
    let err = select_candidates(&ext_at("skill"), fixture_candidates()).unwrap_err();
    assert_eq!(err.code, "skill.add.path_not_found");
}

#[test]
fn already_installed_candidates_are_skipped_not_refused() {
    let installed =
        |id: &str| Ok((id == "foo").then(|| Utf8PathBuf::from(".ivar/skills-local/foo")));
    let (to_install, skipped) =
        split_installed(vec![candidate("foo"), candidate("bar")], installed).unwrap();
    assert_eq!(
        to_install.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        ["bar"]
    );
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].id, "foo");
    assert_eq!(skipped[0].path, ".ivar/skills-local/foo");
}

#[test]
fn the_report_names_what_was_skipped() {
    let outcome = AddOutcome {
        root: Utf8PathBuf::from("/hall"),
        skills: Vec::new(),
        skipped: vec![SkippedSkill {
            id: "foo".to_owned(),
            path: Utf8PathBuf::from("/hall/.ivar/skills-local/foo"),
        }],
    };
    let mut out = Vec::new();
    outcome.write_human(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("Skipped `foo`"), "{text}");
}

fn in_categories(id: &str, categories: &[&str]) -> CandidateSkill {
    CandidateSkill {
        categories: categories.iter().map(|c| (*c).to_owned()).collect(),
        ..candidate(id)
    }
}

fn repo_with_categories() -> Vec<CandidateSkill> {
    vec![
        in_categories("lint", &["rust", "cli"]),
        in_categories("ads", &["marketing"]),
        in_categories("css", &["frontend"]),
        candidate("loose"),
    ]
}

fn ids(candidates: &[CandidateSkill]) -> Vec<&str> {
    candidates.iter().map(|c| c.id.as_str()).collect()
}

fn ctx_with(confirm: std::sync::Arc<dyn crate::action::confirm::Confirm>) -> Ctx {
    Ctx::new(Utf8PathBuf::from("/tmp/unused")).with_confirm(confirm)
}

#[test]
fn discovery_reads_categories_from_frontmatter_and_folder() {
    let temp = fs::TempDir::new().unwrap();
    let root = temp.path().join("repo-1");
    for (dir, md) in [
        ("skills/rust/lint", "---\nname: lint\n---\n"),
        (
            "skills/rust/fmt",
            "---\nname: fmt\ncategory: [cli, tools]\n---\n",
        ),
        ("skills/plain", "---\nname: plain\n---\n"),
    ] {
        fs::ensure_dir(&root.join(dir)).unwrap();
        fs::write_text(&root.join(dir).join("SKILL.md"), md).unwrap();
    }
    let found = discover_candidates(temp.path(), "owner/repo").unwrap();
    let cats = |id: &str| {
        found
            .iter()
            .find(|c| c.id == id)
            .unwrap()
            .categories
            .clone()
    };
    assert_eq!(cats("lint"), ["rust"]);
    assert_eq!(cats("fmt"), ["cli", "tools"]);
    assert!(cats("plain").is_empty());
}

#[test]
fn a_repo_without_categories_is_untouched() {
    let ctx = Ctx::new(Utf8PathBuf::from("/tmp/unused"));
    let all = vec![candidate("a"), candidate("b")];
    let (kept, chosen) = choose_categories(&ctx, &ext_at(""), &[], all).unwrap();
    assert_eq!(ids(&kept), ["a", "b"]);
    assert!(chosen.is_empty());
}

#[test]
fn the_category_flag_keeps_only_matching_skills_without_asking() {
    let ctx = Ctx::new(Utf8PathBuf::from("/tmp/unused"));
    let (kept, chosen) = choose_categories(
        &ctx,
        &ext_at(""),
        &["rust".to_owned(), "frontend".to_owned()],
        repo_with_categories(),
    )
    .unwrap();
    assert_eq!(ids(&kept), ["lint", "css"]);
    assert_eq!(chosen, ["rust", "frontend"]);
}

#[test]
fn an_unknown_category_fails_listing_the_available_ones() {
    let ctx = Ctx::new(Utf8PathBuf::from("/tmp/unused"));
    let err = choose_categories(
        &ctx,
        &ext_at(""),
        &["nope".to_owned()],
        repo_with_categories(),
    )
    .unwrap_err();
    assert_eq!(err.code, "skill.add.unknown_category");
    let text = format!("{err:?}");
    assert!(text.contains("cli, frontend, marketing, rust"), "{text}");
}

#[test]
fn categories_without_a_flag_and_without_a_prompt_are_refused() {
    let ctx = Ctx::new(Utf8PathBuf::from("/tmp/unused"));
    let err = choose_categories(&ctx, &ext_at(""), &[], repo_with_categories()).unwrap_err();
    assert_eq!(err.code, "skill.add.category_required");
}

#[test]
fn categories_are_prompted_for_when_interactive() {
    // Sorted options: cli, frontend, marketing, rust — pick marketing + rust.
    let ctx = ctx_with(fixed_select(true, vec![2, 3]));
    let (kept, chosen) = choose_categories(&ctx, &ext_at(""), &[], repo_with_categories()).unwrap();
    assert_eq!(ids(&kept), ["lint", "ads"]);
    assert_eq!(chosen, ["marketing", "rust"]);
}

#[test]
fn choosing_no_category_is_refused() {
    let ctx = ctx_with(fixed_select(true, vec![]));
    let err = choose_categories(&ctx, &ext_at(""), &[], repo_with_categories()).unwrap_err();
    assert_eq!(err.code, "skill.add.none_selected");
}

#[test]
fn a_path_skips_the_category_prompt() {
    let ctx = Ctx::new(Utf8PathBuf::from("/tmp/unused"));
    let (kept, chosen) =
        choose_categories(&ctx, &ext_at("skills/x"), &[], repo_with_categories()).unwrap();
    assert_eq!(kept.len(), 4);
    assert!(chosen.is_empty());
}

#[test]
fn a_single_candidate_is_chosen_without_asking() {
    let ctx = Ctx::new(Utf8PathBuf::from("/tmp/unused"));
    let only = vec![candidate("solo")];
    let chosen = choose_skills(&ctx, "owner/repo", &only).unwrap();
    assert_eq!(chosen.len(), 1);
    assert_eq!(chosen[0].id, "solo");
}

#[test]
fn several_candidates_follow_the_selection() {
    let ctx = ctx_with(fixed_select(true, vec![1]));
    let all = vec![candidate("a"), candidate("b"), candidate("c")];
    let chosen = choose_skills(&ctx, "owner/repo", &all).unwrap();
    assert_eq!(
        chosen.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        ["b"]
    );
}

#[test]
fn an_empty_selection_is_refused() {
    let ctx = ctx_with(fixed_select(true, vec![]));
    let all = vec![candidate("a"), candidate("b")];
    let err = choose_skills(&ctx, "owner/repo", &all).unwrap_err();
    assert_eq!(err.code, "skill.add.none_selected");
}

#[test]
fn several_candidates_without_a_prompt_ask_for_a_path() {
    let ctx = Ctx::new(Utf8PathBuf::from("/tmp/unused"));
    let all = vec![candidate("a"), candidate("b")];
    let err = choose_skills(&ctx, "owner/repo", &all).unwrap_err();
    assert_eq!(err.code, "skill.add.multiple_choices");
}

#[test]
fn duplicate_ids_in_the_candidates_are_refused() {
    let dup = vec![candidate_at("a/foo"), candidate_at("b/foo")];
    let err = select_candidates(&ext_at(""), dup).unwrap_err();
    assert_eq!(err.code, "skill.add.duplicate_id");
}

/// A tarball holding `skills/<id>/SKILL.md` for each id.
fn tarball_of(ids: &[&str]) -> Vec<u8> {
    let temp = fs::TempDir::new().unwrap();
    let repo = temp.path().join("toolkit-abc");
    for id in ids {
        let dir = repo.join("skills").join(id);
        fs::ensure_dir(&dir).unwrap();
        fs::write_text(
            &dir.join("SKILL.md"),
            &format!("---\nname: {id}\ndescription: upstream {id}\n---\n\nbody\n"),
        )
        .unwrap();
    }
    let out = std::process::Command::new("tar")
        .args(["czf", "-", "-C", temp.path().as_str(), "toolkit-abc"])
        .output()
        .unwrap();
    assert!(out.status.success());
    out.stdout
}

fn two_skills(_repo: &str, _ref: &str) -> Result<Vec<u8>, Failure> {
    Ok(tarball_of(&["lint", "fmt"]))
}

fn hall_with_repos(names: &[&str]) -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = crate::test_support::seeded_hall();
    let layout = crate::store::layout::Layout::at(root.clone());
    let mut manifest = Manifest::read(&layout).unwrap().unwrap();
    for name in names {
        manifest = manifest
            .with_repo_added(crate::store::manifest::Repo::new(
                RepoName::new(*name).unwrap(),
                format!("/tmp/origins/{name}"),
                crate::domain::name::BranchName::new("main").unwrap(),
            ))
            .unwrap();
    }
    Manifest::write(&layout, &manifest).unwrap();
    (guard, root)
}

fn add_input(path: Option<&str>, repos: &[&str]) -> AddInput {
    AddInput {
        repo: "owner/toolkit".to_owned(),
        path: path.map(str::to_owned),
        ref_: None,
        categories: Vec::new(),
        repos: repos.iter().map(|r| (*r).to_owned()).collect(),
        hall: false,
    }
}

fn skill_md(root: &Utf8Path, id: &str) -> String {
    let layout = crate::store::layout::Layout::at(root.to_path_buf());
    fs::read_text(&layout.hall_skills_local().join(id).join("SKILL.md"))
        .unwrap()
        .unwrap()
}

#[test]
fn repos_flag_scopes_a_single_installed_skill() {
    let (_guard, root) = hall_with_repos(&["a", "b"]);
    let ctx = Ctx::new(root.clone()).with_tarball_fetcher(two_skills);

    add(&ctx, &add_input(Some("skills/lint"), &["a", "b"])).unwrap();

    let md = skill_md(&root, "lint");
    let fm = crate::store::skill::parse_frontmatter(&md)
        .unwrap()
        .unwrap();
    assert_eq!(fm.repos, ["a", "b"], "{md}");
}

#[test]
fn repos_flag_scopes_every_skill_under_a_folder() {
    let (_guard, root) = hall_with_repos(&["a", "b"]);
    let ctx = Ctx::new(root.clone())
        .with_tarball_fetcher(two_skills)
        .with_confirm(fixed_select(true, vec![0, 1]));

    let report = add(&ctx, &add_input(Some("skills"), &["a", "b"])).unwrap();

    assert_eq!(report.value.skills.len(), 2);
    for id in ["lint", "fmt"] {
        let md = skill_md(&root, id);
        let fm = crate::store::skill::parse_frontmatter(&md)
            .unwrap()
            .unwrap();
        assert_eq!(fm.repos, ["a", "b"], "{md}");
    }
}

#[test]
fn without_repos_flag_the_skill_stays_hall_wide() {
    let (_guard, root) = hall_with_repos(&["a"]);
    let ctx = Ctx::new(root.clone()).with_tarball_fetcher(two_skills);

    add(&ctx, &add_input(Some("skills/lint"), &[])).unwrap();

    assert!(!skill_md(&root, "lint").contains("repos"));
}

#[test]
fn an_unknown_repo_is_refused_and_nothing_is_installed() {
    let (_guard, root) = hall_with_repos(&["a", "b"]);
    let ctx = Ctx::new(root.clone()).with_tarball_fetcher(two_skills);

    let err = add(&ctx, &add_input(Some("skills/lint"), &["a", "missing"])).unwrap_err();

    assert_eq!(err.code, "skill.add.unknown_repo");
    assert!(err.what.contains("missing"), "{}", err.what);
    assert!(err.what.contains("a, b"), "{}", err.what);
    let layout = crate::store::layout::Layout::at(root);
    assert!(!fs::exists(&layout.hall_skills_local().join("lint")).unwrap());
    assert!(!fs::exists(&layout.hall_skills().join("lint")).unwrap());
}

#[test]
fn a_skill_that_neither_its_header_nor_its_repository_names_is_refused() {
    let (_guard, root) = hall_with_repos(&[]);
    // A hall that has a skill already.
    fs::ensure_dir(&root.join(".ivar/skills-local/other")).unwrap();
    // `skills/..` is the root of the repository, and `..` names no folder.
    let ctx = Ctx::new(root).with_tarball_fetcher(|_, _| Ok(tarball_of(&[".."])));
    let input = AddInput {
        repo: "owner/_".to_owned(),
        ..add_input(None, &[])
    };

    let err = add(&ctx, &input).unwrap_err();

    assert_eq!(err.code, "skill.add.no_name");
    for part in ["no usable name", "`name:`", "SKILL.md"] {
        assert!(err.what.contains(part), "{}", err.what);
    }
}
