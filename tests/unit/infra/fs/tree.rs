#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::error::Failure;
use crate::infra::fs::{
    SymlinkTarget, canonicalize, create_symlink, read_symlink, read_text, write_text,
};
use crate::test_support::utf8_temp_dir;

/// `<root>/repo/skills/foo/SKILL.md`, as a downloaded repository looks, and a
/// file next to the repository that no skill may reach.
fn repo_with_skill() -> (tempfile::TempDir, Utf8PathBuf, Utf8PathBuf) {
    let (guard, root) = utf8_temp_dir();
    let repo = root.join("repo");
    let skill = repo.join("skills/foo");
    ensure_dir(&skill).unwrap();
    write_text(&skill.join("SKILL.md"), "body").unwrap();
    write_text(&root.join("secret.txt"), "secret").unwrap();
    (guard, repo, skill)
}

/// Link `d` in the skill to a folder deeper in the repository. Followed,
/// `d/../../../..` is the repository; read as text, it is the folder the
/// repository is in.
fn link_a_deeper_folder(repo: &Utf8Path, skill: &Utf8Path) {
    ensure_dir(&repo.join("a/b/c/e")).unwrap();
    create_symlink(Utf8Path::new("../../a/b/c/e"), &skill.join("d")).unwrap();
}

fn escaping(error: &Error) -> &str {
    match error {
        Error::EscapingLink { path } => path.file_name().unwrap(),
        other => panic!("expected an escaping link, got {other}"),
    }
}

#[test]
fn a_link_out_of_the_repository_cancels_the_copy_and_is_named() {
    let (_guard, repo, skill) = repo_with_skill();
    let secret = repo.parent().unwrap().join("secret.txt");
    for (name, target) in [
        ("relative.txt", Utf8PathBuf::from("../../../secret.txt")),
        ("absolute.txt", secret),
    ] {
        create_symlink(&target, &skill.join(name)).unwrap();
        let dst = repo.parent().unwrap().join("dst");

        let error = copy_dir_within(&skill, &dst, &repo).unwrap_err();

        assert_eq!(escaping(&error), name);
        remove_path(&dst).unwrap();
        remove_path(&skill.join(name)).unwrap();
    }
}

#[test]
fn a_link_that_leaves_the_repository_through_another_link_is_refused() {
    let (_guard, repo, skill) = repo_with_skill();
    ensure_dir(&repo.join("shared")).unwrap();
    create_symlink(Utf8Path::new("../../shared"), &skill.join("dir")).unwrap();
    create_symlink(
        Utf8Path::new("dir/../../secret.txt"),
        &skill.join("hidden.txt"),
    )
    .unwrap();

    let error = copy_dir_within(&skill, &repo.parent().unwrap().join("dst"), &repo).unwrap_err();

    assert_eq!(escaping(&error), "hidden.txt");
}

#[test]
fn a_skill_folder_that_is_itself_a_link_out_of_the_repository_is_refused() {
    let (_guard, repo, _skill) = repo_with_skill();
    let outside = repo.parent().unwrap().join("outside");
    ensure_dir(&outside).unwrap();
    write_text(&outside.join("SKILL.md"), "outside").unwrap();
    create_symlink(&outside, &repo.join("skills/evil")).unwrap();
    let dst = repo.parent().unwrap().join("dst");

    let error = copy_dir_within(&repo.join("skills/evil"), &dst, &repo).unwrap_err();

    assert_eq!(escaping(&error), "evil");
    assert_eq!(read_text(&dst.join("SKILL.md")).unwrap(), None);
}

#[test]
fn links_inside_the_repository_keep_working() {
    let (_guard, repo, skill) = repo_with_skill();
    ensure_dir(&repo.join("shared")).unwrap();
    write_text(&repo.join("shared/rules.md"), "rules").unwrap();
    ensure_dir(&skill.join("sub")).unwrap();
    let own = [
        ("AGENTS.md", "SKILL.md"),
        ("sub/AGENTS.md", "../SKILL.md"),
        ("sub/CLAUDE.md", "./../SKILL.md"),
    ];
    for (link, text) in own {
        create_symlink(Utf8Path::new(text), &skill.join(link)).unwrap();
    }
    create_symlink(
        Utf8Path::new("../../shared/rules.md"),
        &skill.join("rules.md"),
    )
    .unwrap();
    create_symlink(Utf8Path::new("../../shared"), &skill.join("shared")).unwrap();
    let dst = repo.parent().unwrap().join("dst");

    copy_dir_within(&skill, &dst, &repo).unwrap();

    for (link, text) in own {
        assert_eq!(
            read_symlink(&dst.join(link)).unwrap(),
            SymlinkTarget::Target(Utf8PathBuf::from(text))
        );
    }
    for path in ["rules.md", "shared/rules.md"] {
        assert_eq!(
            read_text(&dst.join(path)).unwrap().as_deref(),
            Some("rules")
        );
    }
    assert_eq!(
        read_symlink(&dst.join("shared")).unwrap(),
        SymlinkTarget::NotASymlink
    );
}

#[test]
fn a_linked_file_is_copied_from_where_the_link_really_leads() {
    let (_guard, repo, skill) = repo_with_skill();
    link_a_deeper_folder(&repo, &skill);
    write_text(&repo.join("secret.txt"), "shared").unwrap();
    create_symlink(
        Utf8Path::new("d/../../../../secret.txt"),
        &skill.join("x.txt"),
    )
    .unwrap();
    let dst = repo.parent().unwrap().join("dst");

    copy_dir_within(&skill, &dst, &repo).unwrap();

    assert_eq!(
        read_text(&dst.join("x.txt")).unwrap().as_deref(),
        Some("shared")
    );
}

#[test]
fn a_linked_folder_is_copied_from_where_the_link_really_leads() {
    let (_guard, repo, skill) = repo_with_skill();
    link_a_deeper_folder(&repo, &skill);
    let outside = repo.parent().unwrap();
    for (parent, text) in [(repo.as_path(), "shared"), (outside, "secret")] {
        ensure_dir(&parent.join("shared")).unwrap();
        write_text(&parent.join("shared/rules.md"), text).unwrap();
    }
    create_symlink(Utf8Path::new("d/../../../../shared"), &skill.join("x")).unwrap();
    let dst = outside.join("dst");

    copy_dir_within(&skill, &dst, &repo).unwrap();

    assert_eq!(
        read_text(&dst.join("x/rules.md")).unwrap().as_deref(),
        Some("shared")
    );
}

#[test]
fn a_skill_reached_through_a_linked_folder_is_copied_from_its_real_place() {
    let (_guard, repo, skill) = repo_with_skill();
    ensure_dir(&repo.join("deep")).unwrap();
    rename(&repo.join("skills"), &repo.join("deep/skills")).unwrap();
    create_symlink(Utf8Path::new("deep/skills"), &repo.join("skills")).unwrap();
    write_text(&repo.join("secret.txt"), "shared").unwrap();
    // In the repository from `deep/skills/foo`, next to it from `skills/foo`.
    create_symlink(Utf8Path::new("../../../secret.txt"), &skill.join("x.txt")).unwrap();
    create_symlink(Utf8Path::new("SKILL.md"), &skill.join("AGENTS.md")).unwrap();
    let dst = repo.parent().unwrap().join("dst");

    copy_dir_within(&skill, &dst, &repo).unwrap();

    assert_eq!(
        read_text(&dst.join("x.txt")).unwrap().as_deref(),
        Some("shared")
    );
    assert_eq!(
        read_symlink(&dst.join("AGENTS.md")).unwrap(),
        SymlinkTarget::Target(Utf8PathBuf::from("SKILL.md"))
    );
}

#[test]
fn a_link_that_would_mean_another_file_in_the_copy_becomes_a_copy() {
    let (_guard, repo, skill) = repo_with_skill();
    link_a_deeper_folder(&repo, &skill);
    write_text(&repo.join("a/b/c/rules.md"), "shared").unwrap();
    write_text(&skill.join("rules.md"), "own").unwrap();
    // In the copy `d` is a folder, and `d/..` the copy itself.
    create_symlink(Utf8Path::new("d/../rules.md"), &skill.join("x.md")).unwrap();
    let dst = repo.parent().unwrap().join("dst");

    copy_dir_within(&skill, &dst, &repo).unwrap();

    assert_eq!(
        read_text(&dst.join("x.md")).unwrap().as_deref(),
        Some("shared")
    );
}

#[test]
fn a_link_to_the_skill_by_the_name_or_place_of_its_folder_becomes_a_copy() {
    let (_guard, repo, skill) = repo_with_skill();
    let by_place = canonicalize(&skill).unwrap().join("SKILL.md");
    create_symlink(Utf8Path::new("../foo/SKILL.md"), &skill.join("name.md")).unwrap();
    create_symlink(&by_place, &skill.join("place.md")).unwrap();
    let dst = repo.parent().unwrap().join("dst");

    copy_dir_within(&skill, &dst, &repo).unwrap();

    for name in ["name.md", "place.md"] {
        assert_eq!(read_text(&dst.join(name)).unwrap().as_deref(), Some("body"));
    }
}

#[test]
fn a_link_that_leads_nowhere_is_left_out() {
    let (_guard, repo, skill) = repo_with_skill();
    create_symlink(Utf8Path::new("generated.md"), &skill.join("later.md")).unwrap();
    let dst = repo.parent().unwrap().join("dst");

    copy_dir_within(&skill, &dst, &repo).unwrap();

    assert_eq!(
        read_symlink(&dst.join("later.md")).unwrap(),
        SymlinkTarget::Absent
    );
}

#[test]
fn a_link_that_was_already_in_the_copy_is_refused_and_nothing_goes_through_it() {
    let (_guard, repo, skill) = repo_with_skill();
    ensure_dir(&skill.join("docs")).unwrap();
    write_text(&skill.join("docs/notes.md"), "notes").unwrap();
    let outside = repo.parent().unwrap().join("outside");
    ensure_dir(&outside).unwrap();
    // `docs` is what a link called `Docs` is on a disk that takes the two for
    // one name. The skill has nothing called `other`.
    for name in ["docs", "other"] {
        let dst = repo.parent().unwrap().join("dst");
        ensure_dir(&dst).unwrap();
        create_symlink(Utf8Path::new("../outside"), &dst.join(name)).unwrap();

        assert!(copy_dir_within(&skill, &dst, &repo).is_err(), "{name}");

        assert_eq!(read_text(&outside.join("notes.md")).unwrap(), None);
        remove_path(&dst).unwrap();
    }
}

#[test]
fn folders_that_link_to_each_other_are_refused_instead_of_copied_forever() {
    let (_guard, repo, skill) = repo_with_skill();
    for (name, other) in [("a", "../b"), ("b", "../a")] {
        ensure_dir(&repo.join(name)).unwrap();
        create_symlink(Utf8Path::new(other), &repo.join(name).join("next")).unwrap();
    }
    create_symlink(Utf8Path::new("../../a"), &skill.join("a")).unwrap();

    let dst = repo.parent().unwrap().join("dst");
    assert!(copy_dir_within(&skill, &dst, &repo).is_err());
}

#[test]
fn links_that_multiply_what_they_lead_to_cannot_take_the_copy_past_its_limit() {
    let (_guard, repo, skill) = repo_with_skill();
    create_symlink(Utf8Path::new("SKILL.md"), &skill.join("AGENTS.md")).unwrap();
    write_text(&repo.join("notes.md"), &"x".repeat(10_000)).unwrap();
    for (folder, next) in [("one", "../two"), ("two", "../notes.md")] {
        ensure_dir(&repo.join(folder)).unwrap();
        for name in ["a", "b"] {
            create_symlink(Utf8Path::new(next), &repo.join(folder).join(name)).unwrap();
        }
    }
    create_symlink(Utf8Path::new("../../one"), &skill.join("one")).unwrap();
    let dst = repo.parent().unwrap().join("dst");
    // 4 KiB each for `SKILL.md`, `AGENTS.md`, `one`, `one/a` and `one/b`, then
    // `notes.md` four times.
    let needed = 5 * 4096 + 4 * 10_000;

    copy_within(&skill, &dst, &repo, needed).unwrap();
    remove_path(&dst).unwrap();
    let error = copy_within(&skill, &dst, &repo, needed - 1).unwrap_err();

    let failure = Failure::from(error);
    assert_eq!(failure.code, "fs.copy_too_large");
    assert!(failure.what.contains(skill.as_str()), "{}", failure.what);
}

#[test]
fn a_downloaded_folder_of_more_than_512_mib_is_refused_before_it_is_copied() {
    let (_guard, repo, skill) = repo_with_skill();
    // Only its length is set, so the file takes no space.
    let big = std::fs::File::create(skill.join("big.bin")).unwrap();
    big.set_len(512 * 1024 * 1024 + 1).unwrap();
    let dst = repo.parent().unwrap().join("dst");

    let error = copy_dir_within(&skill, &dst, &repo).unwrap_err();

    assert!(matches!(error, Error::TooLarge { .. }), "{error}");
}
