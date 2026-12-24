#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::action::Ctx;
use crate::action::skill::add::{AddInput, add};
use crate::action::skill::update::{UpdateInput, UpdateOutcome, update};
use crate::error::Report;
use crate::infra::fs::create_symlink;
use crate::test_support::seeded_hall;

/// The repository `owner/toolkit` as GitHub packs it, put together by `build`
/// inside its root folder.
fn tarball(build: impl Fn(&Utf8Path)) -> Vec<u8> {
    let temp = fs::TempDir::new().unwrap();
    let repo = temp.path().join("owner-toolkit-abc1234");
    fs::ensure_dir(&repo).unwrap();
    build(&repo);
    let out = std::process::Command::new("tar")
        .args([
            "czf",
            "-",
            "-C",
            temp.path().as_str(),
            "owner-toolkit-abc1234",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    out.stdout
}

fn write(path: &Utf8Path, text: &str) {
    fs::ensure_dir(path.parent().unwrap()).unwrap();
    fs::write_text(path, text).unwrap();
}

fn good(_repo: &str, _ref: &str) -> Result<Vec<u8>, Failure> {
    Ok(tarball(|repo| {
        write(
            &repo.join("skills/lint/SKILL.md"),
            "---\nname: lint\ndescription: new\nlicense: MIT\n---\nnew body\n",
        );
        write(&repo.join("skills/lint/added.md"), "added");
    }))
}

/// `skills/lint` links to a file outside the repository.
fn with_escaping_link(_repo: &str, _ref: &str) -> Result<Vec<u8>, Failure> {
    Ok(tarball(|repo| {
        write(
            &repo.join("skills/lint/SKILL.md"),
            "---\nname: lint\n---\nnew body\n",
        );
        create_symlink(
            Utf8Path::new("/etc/hosts"),
            &repo.join("skills/lint/notes.md"),
        )
        .unwrap();
    }))
}

/// `skills/lint` holds a link to the folder around it, so a copy would never end.
fn with_endless_link(_repo: &str, _ref: &str) -> Result<Vec<u8>, Failure> {
    Ok(tarball(|repo| {
        write(
            &repo.join("skills/lint/SKILL.md"),
            "---\nname: lint\n---\nnew body\n",
        );
        create_symlink(Utf8Path::new(".."), &repo.join("skills/lint/up")).unwrap();
    }))
}

fn without_skill_file(_repo: &str, _ref: &str) -> Result<Vec<u8>, Failure> {
    Ok(tarball(|repo| {
        write(&repo.join("skills/lint/README.md"), "moved away");
    }))
}

/// The folder name starts with a dot, so it cannot be a skill id.
fn with_hidden_folder(_repo: &str, _ref: &str) -> Result<Vec<u8>, Failure> {
    Ok(tarball(|repo| {
        write(
            &repo.join("skills/.lint/SKILL.md"),
            "---\nname: lint\n---\n",
        );
    }))
}

/// The connection ends in the middle of the files.
fn cut_short(repo: &str, git_ref: &str) -> Result<Vec<u8>, Failure> {
    let mut whole = good(repo, git_ref)?;
    // Not half of it: `tar` on macOS fills an archive up to 10,240 bytes.
    whole.truncate(100);
    Ok(whole)
}

/// The data goes on after the end of the archive, where `tar` on macOS stops
/// reading.
fn padded(repo: &str, git_ref: &str) -> Result<Vec<u8>, Failure> {
    let mut whole = good(repo, git_ref)?;
    whole.resize(whole.len() + (1 << 20), 0);
    Ok(whole)
}

fn add_from(root: &Utf8Path, fetcher: crate::action::TarballFetcher) -> Result<(), Failure> {
    let ctx = Ctx::new(root.to_path_buf()).with_tarball_fetcher(fetcher);
    add(
        &ctx,
        &AddInput {
            repo: "owner/toolkit".to_owned(),
            path: None,
            ref_: None,
            categories: Vec::new(),
            repos: Vec::new(),
            hall: false,
        },
    )
    .map(|_| ())
}

fn update_from(root: &Utf8Path, fetcher: crate::action::TarballFetcher) -> Report<UpdateOutcome> {
    update(
        &Ctx::new(root.to_path_buf()).with_tarball_fetcher(fetcher),
        &UpdateInput {
            skills: vec!["lint".to_owned()],
        },
    )
    .unwrap()
}

/// Every file under `dir` with its content, to compare before and after.
fn files(dir: &Utf8Path) -> Vec<(String, String)> {
    walkdir::WalkDir::new(dir.as_std_path())
        .sort_by_file_name()
        .into_iter()
        .map(Result::unwrap)
        .filter(|entry| !entry.file_type().is_dir())
        .map(|entry| {
            let path = Utf8Path::from_path(entry.path()).unwrap();
            (
                path.strip_prefix(dir).unwrap().to_string(),
                fs::read_text(path).unwrap().unwrap_or_default(),
            )
        })
        .collect()
}

fn installed_lint(root: &Utf8Path) -> Utf8PathBuf {
    let dir = Layout::at(root.to_path_buf())
        .hall_skills_local()
        .join("lint");
    write(
        &dir.join("SKILL.md"),
        "---\nname: lint\ndescription: old\nsource:\n  repo: owner/toolkit\n  path: skills/lint\n  ref: main\n---\nold body\n",
    );
    write(&dir.join("removed.md"), "removed upstream");
    dir
}

fn staging_is_empty(root: &Utf8Path) -> bool {
    fs::read_dir(&Layout::at(root.to_path_buf()).skills_staging())
        .unwrap()
        .is_empty()
}

#[test]
fn a_skill_that_links_out_of_its_repository_is_not_added() {
    let (_guard, root) = seeded_hall();

    let error = add_from(&root, with_escaping_link).unwrap_err();

    assert_eq!(error.code, "skill.add.copy_failed");
    assert!(error.what.contains("notes.md"), "{}", error.what);
    let local = Layout::at(root.clone()).hall_skills_local();
    assert!(!fs::exists(&local.join("lint")).unwrap());
    assert!(staging_is_empty(&root));
}

#[test]
fn a_download_that_was_cut_short_is_refused() {
    let (_guard, root) = seeded_hall();

    let error = add_from(&root, cut_short).unwrap_err();

    assert_eq!(error.code, "skill.add.extract_failed");
}

#[test]
fn a_download_that_goes_on_after_its_archive_is_installed() {
    let (_guard, root) = seeded_hall();

    add_from(&root, padded).unwrap();

    let local = Layout::at(root).hall_skills_local();
    assert!(fs::exists(&local.join("lint/added.md")).unwrap());
}

#[test]
fn a_folder_that_cannot_be_a_skill_id_is_refused_before_anything_is_copied() {
    let (_guard, root) = seeded_hall();

    let error = add_from(&root, with_hidden_folder).unwrap_err();

    assert_eq!(error.code, "skill.add.invalid_id");
    let local = Layout::at(root).hall_skills_local();
    assert!(!fs::exists(&local.join(".lint")).unwrap());
}

#[test]
fn an_update_that_fails_leaves_the_installed_skill_as_it_was() {
    for (fetcher, reason) in [
        (
            with_escaping_link as crate::action::TarballFetcher,
            "notes.md",
        ),
        (with_endless_link, "ancestor of the copied tree"),
        (without_skill_file, "SKILL.md"),
    ] {
        let (_guard, root) = seeded_hall();
        let lint = installed_lint(&root);
        let before = files(&lint);

        let report = update_from(&root, fetcher);

        let warning = report.warnings.first().unwrap();
        assert_eq!(warning.code, "skill.update.download_failed");
        assert!(warning.what.contains(reason), "{}", warning.what);
        assert_eq!(files(&lint), before);
        assert!(staging_is_empty(&root));
    }
}

#[test]
fn an_update_replaces_the_whole_folder_and_keeps_the_source() {
    let (_guard, root) = seeded_hall();
    let lint = installed_lint(&root);

    let report = update_from(&root, good);

    assert!(report.is_clean(), "{:?}", report.warnings);
    let names: Vec<String> = files(&lint).into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["SKILL.md", "added.md"]);
    let raw = fs::read_text(&lint.join("SKILL.md")).unwrap().unwrap();
    let header = skill::parse_frontmatter(&raw).unwrap().unwrap();
    assert_eq!(header.description.as_deref(), Some("new"));
    assert_eq!(header.source.unwrap().path, "skills/lint");
    assert!(raw.contains("license: MIT\n"), "{raw}");
    assert!(staging_is_empty(&root));
}

#[cfg(target_os = "linux")]
#[test]
fn a_session_installs_a_skill_in_the_hall() {
    use crate::action::session::guard::WritableSet;
    use crate::action::session::sandbox::{Sandbox, landlock_available};
    use crate::domain::name::SessionId;
    use crate::domain::provider::Provider;

    if !landlock_available() {
        return;
    }
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let id = SessionId::new("6f0c9d5f-0000-4000-8000-000000000039").unwrap();
    let view_dir = layout.discovery_session(&id);
    fs::ensure_dir(&view_dir).unwrap();
    let set = WritableSet::from_discovery(&layout, &view_dir).unwrap();
    let sandbox =
        Sandbox::from_writable_set(&set, &layout, None, Provider::ClaudeCode, &id).unwrap();

    let repo_root = root.join("downloaded");
    let dir = repo_root.join("lint");
    write(
        &dir.join("SKILL.md"),
        "---\nname: lint\ndescription: d\n---\nbody\n",
    );
    let source = ExternalRef {
        repo: "owner/toolkit".to_owned(),
        path: "lint".to_owned(),
        git_ref: "main".to_owned(),
        sha: None,
        categories: Vec::new(),
    };
    let elsewhere = layout.ivar_dir().join("elsewhere.txt");
    let skills_local = layout.hall_skills_local();
    let (first, second, refused) = std::thread::spawn(move || {
        sandbox.apply().unwrap();
        let id = RepoName::new("lint").unwrap();
        let downloaded = Downloaded {
            id: &id,
            repo_root: &repo_root,
            dir: &dir,
            description: None,
            source: &source,
            repos: None,
        };
        (
            install(&layout, &skills_local, &downloaded).map(|_| ()),
            install(&layout, &skills_local, &downloaded).map(|_| ()),
            fs::write_text(&elsewhere, "x"),
        )
    })
    .join()
    .unwrap();

    first.unwrap();
    second.unwrap();
    assert!(refused.is_err(), "a file outside the roots was writable");
}
