#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::store::layout::Layout;
use crate::test_support::seeded_hall;

fn write_skill(root: &camino::Utf8Path, id: &str, source: Option<&str>) {
    let dir = Layout::at(root.to_path_buf()).hall_skills().join(id);
    fs::ensure_dir(&dir).unwrap();
    let source_block = if let Some(repo) = source {
        format!("\nsource:\n  repo: \"{repo}\"\n  path: \"skills/{id}\"\n  ref: \"main\"")
    } else {
        String::new()
    };
    fs::write_text(
        &dir.join("SKILL.md"),
        &format!(
            "---\nname: {id}\ndescription: test skill{src}\n---\n\nbody\n",
            src = source_block
        ),
    )
    .unwrap();
}

#[test]
fn update_authored_skill_is_a_noop_with_warning() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "refactor", None);

    let ctx = Ctx::new(root);
    let report = update(
        &ctx,
        &UpdateInput {
            skills: vec!["refactor".to_owned()],
        },
    )
    .unwrap();

    assert_eq!(report.value.processed, 1);
    assert!(!report.warnings.is_empty());
    assert_eq!(report.warnings[0].code, "skill.update.authored_noop");
    assert_eq!(report.warnings[0].subject, "refactor");
}

fn offline(_repo: &str, _ref: &str) -> Result<Vec<u8>, crate::error::Failure> {
    Err(crate::error::Failure::failed(
        "test.offline",
        "unit tests never reach the network",
    ))
}

#[test]
fn update_external_skill_never_reaches_the_network_in_tests() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "external-skill", Some("owner/toolkit"));

    let ctx = Ctx::new(root).with_tarball_fetcher(offline);
    let report = update(
        &ctx,
        &UpdateInput {
            skills: vec!["external-skill".to_owned()],
        },
    )
    .unwrap();

    assert_eq!(report.value.processed, 1);
    assert_eq!(report.warnings[0].code, "skill.update.download_failed");
    assert!(report.warnings[0].what.contains("never reach the network"));
}

#[test]
fn one_failing_skill_does_not_abort_the_batch() {
    let (_guard, root) = seeded_hall();
    // Authored skill — no-op (always succeeds)
    write_skill(&root, "authored", None);
    // External skill — its download fails
    write_skill(&root, "external", Some("owner/toolkit"));

    let ctx = Ctx::new(root).with_tarball_fetcher(offline);
    let report = update(
        &ctx,
        &UpdateInput {
            skills: vec!["authored".to_owned(), "external".to_owned()],
        },
    )
    .unwrap();

    // Both skills were processed.
    assert_eq!(report.value.processed, 2);
    // Two warnings: one authored_noop, one download_failed.
    assert_eq!(report.warnings.len(), 2);
    assert_eq!(report.warnings[0].code, "skill.update.authored_noop");
    assert_eq!(report.warnings[1].code, "skill.update.download_failed");
}

#[test]
fn a_name_no_skill_has_is_a_warning_and_the_others_go_on() {
    let (_guard, root) = seeded_hall();
    write_categorized(&root, "lint", "[]");
    let ctx = Ctx::new(root.clone()).with_tarball_fetcher(upstream);

    let report = update(
        &ctx,
        &UpdateInput {
            skills: ["lnit", "../lint", "lint"].map(str::to_owned).to_vec(),
        },
    )
    .unwrap();

    let warned: Vec<(&str, &str)> = report
        .warnings
        .iter()
        .map(|w| (w.code, w.subject.as_str()))
        .collect();
    assert_eq!(
        warned,
        [
            ("skill.update.not_found", "lnit"),
            ("skill.update.not_found", "../lint")
        ]
    );
    assert_eq!(report.value.processed, 1);
    assert!(local_skill(&root, "lint").contains("upstream lint"));
}

fn local_skill(root: &camino::Utf8Path, id: &str) -> String {
    fs::read_text(
        &Layout::at(root.to_path_buf())
            .hall_skills_local()
            .join(id)
            .join("SKILL.md"),
    )
    .unwrap()
    .unwrap()
}

#[test]
fn without_names_every_external_skill_of_both_roots_is_updated() {
    let (_guard, root) = seeded_hall();
    write_categorized(&root, "lint", "[]");
    write_skill(&root, "refactor", None);
    let shared = Layout::at(root.clone()).hall_skills().join("ads");
    fs::ensure_dir(&shared).unwrap();
    fs::write_text(
        &shared.join("SKILL.md"),
        "---\nname: ads\nsource:\n  repo: owner/toolkit\n  path: skills/marketing/ads\n  ref: main\n---\nold\n",
    )
    .unwrap();
    let ctx = Ctx::new(root.clone()).with_tarball_fetcher(upstream);

    let report = update(&ctx, &UpdateInput { skills: Vec::new() }).unwrap();

    assert!(report.is_clean(), "{:?}", report.warnings);
    assert_eq!(report.value.processed, 2);
    assert!(local_skill(&root, "lint").contains("upstream lint"));
    let ads = fs::read_text(&shared.join("SKILL.md")).unwrap().unwrap();
    assert!(ads.contains("upstream ads"), "{ads}");
}

#[test]
fn a_hall_skill_records_no_commit_even_when_it_came_with_one() {
    let (_guard, root) = seeded_hall();
    let dir = Layout::at(root.clone()).hall_skills_local().join("lint");
    fs::ensure_dir(&dir).unwrap();
    fs::write_text(
        &dir.join("SKILL.md"),
        "---\nname: lint\nsource:\n  repo: owner/toolkit\n  path: skills/rust/lint\n  ref: main\n  sha: \"0123456789abcdef0123456789abcdef01234567\"\n  categories: [rust]\n---\n",
    )
    .unwrap();

    update(
        &Ctx::new(root.clone()).with_tarball_fetcher(upstream),
        &UpdateInput { skills: Vec::new() },
    )
    .unwrap();

    // `fmt` is new in the category, and takes its source from `lint`.
    for id in ["lint", "fmt"] {
        let text = local_skill(&root, id);
        assert!(
            text.contains(&format!("upstream {id}")) && !text.contains("sha:"),
            "{text}"
        );
    }
}

#[test]
fn a_repository_is_downloaded_once_even_when_it_fails() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static DOWNLOADS: AtomicUsize = AtomicUsize::new(0);
    fn unreachable(_repo: &str, _ref: &str) -> Result<Vec<u8>, Failure> {
        DOWNLOADS.fetch_add(1, Ordering::SeqCst);
        Err(Failure::failed("test.offline", "no network"))
    }
    let (_guard, root) = seeded_hall();
    write_categorized(&root, "lint", "[rust]");
    write_categorized(&root, "fmt", "[rust]");

    let report = update(
        &Ctx::new(root).with_tarball_fetcher(unreachable),
        &UpdateInput { skills: Vec::new() },
    )
    .unwrap();

    let failed: Vec<&str> = report.warnings.iter().map(|w| w.subject.as_str()).collect();
    assert_eq!(failed, ["fmt", "lint", "owner/toolkit"]);
    assert_eq!(DOWNLOADS.load(Ordering::SeqCst), 1);
}

/// An upstream repo whose `rust` category holds `lint` and a newly added
/// `fmt`, next to `ads` in another category.
fn upstream(_repo: &str, _ref: &str) -> Result<Vec<u8>, crate::error::Failure> {
    let temp = fs::TempDir::new().unwrap();
    let repo = temp.path().join("toolkit-abc");
    for (id, cat) in [("lint", "rust"), ("fmt", "rust"), ("ads", "marketing")] {
        let dir = repo.join("skills").join(cat).join(id);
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
    Ok(out.stdout)
}

fn write_categorized(root: &camino::Utf8Path, id: &str, categories: &str) {
    let dir = Layout::at(root.to_path_buf()).hall_skills_local().join(id);
    fs::ensure_dir(&dir).unwrap();
    fs::write_text(
        &dir.join("SKILL.md"),
        &format!(
            "---\nname: {id}\ndescription: old\nsource:\n  repo: owner/toolkit\n  path: skills/rust/{id}\n  ref: main\n  categories: {categories}\n---\n\nold body\n"
        ),
    )
    .unwrap();
}

#[test]
fn update_installs_new_skills_that_joined_a_chosen_category() {
    let (_guard, root) = seeded_hall();
    write_categorized(&root, "lint", "[rust]");

    let ctx = Ctx::new(root.clone()).with_tarball_fetcher(upstream);
    let report = update(
        &ctx,
        &UpdateInput {
            skills: vec!["lint".to_owned()],
        },
    )
    .unwrap();

    assert!(report.is_clean(), "{:?}", report.warnings);
    assert_eq!(report.value.added, ["fmt"]);
    let local = Layout::at(root).hall_skills_local();
    let fmt = fs::read_text(&local.join("fmt").join("SKILL.md"))
        .unwrap()
        .unwrap();
    assert!(fmt.contains("categories"), "{fmt}");
    assert!(fmt.contains("rust"), "{fmt}");
    assert!(!fs::exists(&local.join("ads")).unwrap());
    // The refreshed skill keeps its chosen categories.
    let lint = fs::read_text(&local.join("lint").join("SKILL.md"))
        .unwrap()
        .unwrap();
    assert!(
        lint.contains("upstream lint") && lint.contains("rust"),
        "{lint}"
    );
}

#[test]
fn update_without_chosen_categories_adds_nothing() {
    let (_guard, root) = seeded_hall();
    write_categorized(&root, "lint", "[]");

    let ctx = Ctx::new(root.clone()).with_tarball_fetcher(upstream);
    let report = update(
        &ctx,
        &UpdateInput {
            skills: vec!["lint".to_owned()],
        },
    )
    .unwrap();

    assert!(report.value.added.is_empty());
    assert!(!fs::exists(&Layout::at(root).hall_skills_local().join("fmt")).unwrap());
}

/// An upstream whose `lint` declares `repos: [y]`.
fn upstream_with_repos(_repo: &str, _ref: &str) -> Result<Vec<u8>, crate::error::Failure> {
    let temp = fs::TempDir::new().unwrap();
    let dir = temp.path().join("toolkit-abc/skills/rust/lint");
    fs::ensure_dir(&dir).unwrap();
    fs::write_text(
        &dir.join("SKILL.md"),
        "---\nname: lint\ndescription: upstream lint\nrepos: [y]\n---\n\nnew body\n",
    )
    .unwrap();
    let out = std::process::Command::new("tar")
        .args(["czf", "-", "-C", temp.path().as_str(), "toolkit-abc"])
        .output()
        .unwrap();
    assert!(out.status.success());
    Ok(out.stdout)
}

fn write_scoped(root: &camino::Utf8Path, id: &str, repos: Option<&str>) {
    let dir = Layout::at(root.to_path_buf()).hall_skills_local().join(id);
    fs::ensure_dir(&dir).unwrap();
    let repos = repos.map(|r| format!("repos: {r}\n")).unwrap_or_default();
    fs::write_text(
        &dir.join("SKILL.md"),
        &format!(
            "---\nname: {id}\ndescription: old\n{repos}source:\n  repo: owner/toolkit\n  path: skills/rust/{id}\n  ref: main\n---\n\nold body\n"
        ),
    )
    .unwrap();
}

fn refreshed_lint(root: &camino::Utf8Path, fetcher: crate::action::TarballFetcher) -> String {
    let ctx = Ctx::new(root.to_path_buf()).with_tarball_fetcher(fetcher);
    let report = update(
        &ctx,
        &UpdateInput {
            skills: vec!["lint".to_owned()],
        },
    )
    .unwrap();
    assert!(report.is_clean(), "{:?}", report.warnings);
    fs::read_text(
        &Layout::at(root.to_path_buf())
            .hall_skills_local()
            .join("lint")
            .join("SKILL.md"),
    )
    .unwrap()
    .unwrap()
}

#[test]
fn update_keeps_the_local_repos_scope() {
    let (_guard, root) = seeded_hall();
    write_scoped(&root, "lint", Some("[x]"));

    let md = refreshed_lint(&root, upstream);

    let fm = crate::store::skill::parse_frontmatter(&md)
        .unwrap()
        .unwrap();
    assert_eq!(fm.repos, ["x"], "{md}");
    assert!(
        md.contains("upstream lint") && md.contains("source"),
        "{md}"
    );
}

#[test]
fn update_prefers_the_local_repos_over_upstream() {
    let (_guard, root) = seeded_hall();
    write_scoped(&root, "lint", Some("[x]"));

    let md = refreshed_lint(&root, upstream_with_repos);

    let fm = crate::store::skill::parse_frontmatter(&md)
        .unwrap()
        .unwrap();
    assert_eq!(fm.repos, ["x"], "{md}");
    assert!(md.contains("new body"), "{md}");
}

#[test]
fn update_keeps_a_hall_wide_skill_hall_wide() {
    let (_guard, root) = seeded_hall();
    write_scoped(&root, "lint", None);

    let md = refreshed_lint(&root, upstream_with_repos);

    let fm = crate::store::skill::parse_frontmatter(&md)
        .unwrap()
        .unwrap();
    assert!(fm.repos.is_empty(), "{md}");
}
