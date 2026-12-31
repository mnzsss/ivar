#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;

use rstest::rstest;

use super::*;
use crate::domain::provider::Provider;
use crate::test_support::utf8_temp_dir;

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn write_skill(layout: &GlobalLayout, id: &str, text: &str) {
    let dir = layout.skill(id);
    fs::ensure_dir(&dir).unwrap();
    fs::write_text(&dir.join("SKILL.md"), text).unwrap();
}

#[test]
fn everything_is_under_one_folder_a_hall_at_home_does_not_use() {
    let layout = GlobalLayout::at(Utf8Path::new("/home/me"));

    for path in [
        layout.repo(),
        layout.skill("notes"),
        layout.download_hash("lint", COMMIT),
        layout.config(),
        layout.staging(),
        layout.lock(),
    ] {
        assert!(path.starts_with("/home/me/.ivar/global/"), "{path}");
    }
}

#[test]
fn the_choices_of_a_machine_survive_a_round_trip() {
    let (_guard, home) = utf8_temp_dir();
    let layout = GlobalLayout::at(&home);
    assert_eq!(read_config(&layout).unwrap(), None);

    let config = GlobalConfig::new(
        BTreeSet::from([Provider::Codex, Provider::ClaudeCode]),
        BTreeSet::from(["notes".to_owned()]),
    );
    write_config(&layout, &config).unwrap();

    assert_eq!(read_config(&layout).unwrap(), Some(config));
}

#[test]
fn a_choice_a_newer_ivar_wrote_is_not_replaced() {
    let (_guard, home) = utf8_temp_dir();
    let layout = GlobalLayout::at(&home);
    fs::ensure_dir(&layout.settings()).unwrap();
    let newer = "{\"version\": 9, \"providers\": [\"claude-code\"]}";
    fs::write_text(&layout.config(), newer).unwrap();

    assert!(write_config(&layout, &GlobalConfig::default()).is_err());

    assert_eq!(fs::read_text(&layout.config()).unwrap().unwrap(), newer);
}

#[test]
fn a_key_nobody_reads_in_the_choices_is_an_error() {
    let (_guard, home) = utf8_temp_dir();
    let layout = GlobalLayout::at(&home);
    fs::ensure_dir(&layout.settings()).unwrap();
    let typo = "{\"version\": 1, \"providers\": [\"claude-code\"], \"disable\": [\"notes\"]}";
    fs::write_text(&layout.config(), typo).unwrap();

    let failure = Failure::from(read_config(&layout).unwrap_err());

    assert!(failure.what.contains("`disable`"), "{}", failure.what);
    assert_eq!(fs::read_text(&layout.config()).unwrap().unwrap(), typo);
}

#[test]
fn only_a_pointer_with_an_exact_version_names_a_commit() {
    let (_guard, home) = utf8_temp_dir();
    let layout = GlobalLayout::at(&home);
    write_skill(
        &layout,
        "notes",
        "---\nname: notes\ndescription: mine\n---\n",
    );
    write_skill(
        &layout,
        "lint",
        &format!(
            "---\nname: lint\nsource:\n  repo: acme/toolkit\n  path: skills/lint\n  ref: HEAD\n  sha: \"{COMMIT}\"\n---\n"
        ),
    );
    write_skill(
        &layout,
        "old",
        "---\nname: old\nsource:\n  repo: acme/toolkit\n  path: .\n  ref: HEAD\n---\n",
    );

    let found = read_skills(&layout.skills()).unwrap();

    let commits: Vec<_> = found
        .skills
        .iter()
        .map(|skill| (skill.id.as_str(), skill.commit()))
        .collect();
    assert_eq!(
        commits,
        [("lint", Some(COMMIT)), ("notes", None), ("old", None)]
    );
    assert_eq!(found.unreadable, []);
}

#[test]
fn a_folder_no_command_can_use_is_named_and_the_others_are_read() {
    let (_guard, home) = utf8_temp_dir();
    let layout = GlobalLayout::at(&home);
    write_skill(&layout, "notes", "---\nname: notes\n---\n");
    write_skill(&layout, "broken", "---\ndescription: Use when: x\n---\n");
    write_skill(&layout, "bare", "just text\n");
    for (id, repo, path, git_ref) in [
        ("address", "https://me:s3cr3t@host/kit", "a", "HEAD"),
        ("elsewhere", "../../user", "a", "HEAD"),
        ("outside", "acme/kit", "../../a", "HEAD"),
        ("sideways", "acme/kit", "a", "../../../user"),
    ] {
        let source = format!("source:\n  repo: {repo}\n  path: {path}\n  ref: {git_ref}");
        write_skill(&layout, id, &format!("---\nname: {id}\n{source}\n---\n"));
    }
    for (id, text) in [
        ("borrowed", home.join("text.md")),
        ("own-link", layout.skill("own-link").join("text.md")),
    ] {
        fs::ensure_dir(&layout.skill(id)).unwrap();
        fs::write_text(&text, &format!("---\nname: {id}\n---\n")).unwrap();
        fs::create_symlink(&text, &layout.skill(id).join("SKILL.md")).unwrap();
    }
    fs::ensure_dir(&layout.skill("empty")).unwrap();
    fs::ensure_dir(&layout.skill(".trash")).unwrap();
    fs::write_text(&layout.skills().join("README.md"), "about").unwrap();
    for (id, target) in [("linked", "notes"), ("loop", "loop")] {
        fs::create_symlink(&layout.skill(target), &layout.skill(id)).unwrap();
    }

    let found = read_skills(&layout.skills()).unwrap();

    let read: Vec<&str> = found.skills.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(read, ["notes", "own-link"]);
    let named: Vec<&str> = found.unreadable.iter().map(|(n, _)| n.as_str()).collect();
    let refused = "address bare borrowed broken elsewhere empty linked loop outside sideways";
    assert_eq!(named, refused.split(' ').collect::<Vec<_>>());
    let reasons = format!("{:?}", found.unreadable);
    assert!(!reasons.contains("s3cr3t"), "{reasons}");
}

#[test]
fn a_repository_without_a_skills_folder_has_no_skills() {
    let (_guard, home) = utf8_temp_dir();

    let found = read_skills(&GlobalLayout::at(&home).skills()).unwrap();

    assert_eq!(found, GlobalSkills::default());
}

#[rstest]
#[case::to_a_folder("elsewhere")]
#[case::to_nothing("nowhere")]
fn a_repository_whose_skills_folder_is_a_link_is_refused(#[case] target: &str) {
    let (_guard, home) = utf8_temp_dir();
    let layout = GlobalLayout::at(&home);
    fs::ensure_dir(&layout.repo()).unwrap();
    fs::ensure_dir(&home.join("elsewhere")).unwrap();
    fs::create_symlink(&home.join(target), &layout.skills()).unwrap();

    let error = read_skills(&layout.skills()).unwrap_err();

    assert_eq!(error.code, "skill.global.not_a_folder");
}

#[test]
fn a_skill_file_that_cannot_be_read_is_named_with_the_cause() {
    let (_guard, home) = utf8_temp_dir();
    let layout = GlobalLayout::at(&home);
    fs::ensure_dir(&layout.skill("loopy")).unwrap();
    let file = layout.skill("loopy").join("SKILL.md");
    fs::create_symlink(&file, &file).unwrap();

    let found = read_skills(&layout.skills()).unwrap();

    let reason = &found.unreadable.first().unwrap().1;
    assert!(reason.contains("symbolic links"), "{reason}");
}

#[test]
fn a_commit_of_digits_stays_a_text() {
    let digits = "1234567890123456789012345678901234567890";
    let source = ExternalRef {
        repo: "owner/toolkit".to_owned(),
        path: "skills/lint".to_owned(),
        git_ref: "HEAD".to_owned(),
        sha: Some(digits.to_owned()),
        categories: vec!["checks".to_owned()],
    };
    let text = pointer("lint", &source).unwrap();
    assert!(text.contains(&format!("sha: \"{digits}\"")), "{text}");
    assert_eq!(
        parse_frontmatter(&text).unwrap().unwrap().source,
        Some(source)
    );
}
