#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;

use super::*;

fn links(name: &str) -> HallEntries {
    HallEntries {
        links: BTreeSet::from([name.to_owned()]),
        ..HallEntries::default()
    }
}

#[cfg(unix)]
#[test]
fn an_unprotected_ivar_entry_is_obsolete_and_removed_but_a_protected_one_stays() {
    let temp = tempfile::tempdir().unwrap();
    let dir = camino::Utf8Path::from_path(temp.path()).unwrap();
    let outside = tempfile::tempdir().unwrap();
    let hall_links = links("ivar-foo");
    let add_entries = || {
        std::fs::create_dir_all(dir.join("ivar-bar")).unwrap();
        if std::fs::symlink_metadata(dir.join("ivar-foo")).is_err() {
            std::os::unix::fs::symlink(outside.path(), dir.join("ivar-foo")).unwrap();
        }
    };
    let is_link = || std::fs::symlink_metadata(dir.join("ivar-foo")).is_ok();

    add_entries();
    let obsolete: Vec<String> = inspect(dir, true, &hall_links)
        .unwrap()
        .into_iter()
        .filter(|inspection| inspection.integrity == Integrity::Obsolete)
        .map(|inspection| inspection.id)
        .collect();
    assert_eq!(obsolete, ["bar"]);

    let changes = materialise(dir, &hall_links).unwrap();
    assert!(!dir.join("ivar-bar").exists());
    assert!(is_link());
    assert!(changes.iter().all(|change| change.dir_name != "ivar-foo"));

    add_entries();
    let changes = remove(dir, &hall_links).unwrap();
    assert!(!dir.join("ivar-bar").exists());
    assert!(is_link());
    assert!(changes.iter().all(|change| change.dir_name != "ivar-foo"));
}

#[test]
fn remove_takes_a_shipped_copy_even_under_a_protected_name() {
    let temp = tempfile::tempdir().unwrap();
    let dir = camino::Utf8Path::from_path(temp.path()).unwrap();
    materialise(dir, &HallEntries::default()).unwrap();
    let name = "ivar-execute-approved-plan";

    remove(dir, &links(name)).unwrap();

    assert!(!dir.join(name).exists());
}

#[test]
fn a_hall_skills_own_folder_under_a_shipped_name_is_never_overwritten_or_deleted() {
    let temp = tempfile::tempdir().unwrap();
    let dir = camino::Utf8Path::from_path(temp.path()).unwrap();
    let name = "ivar-execute-approved-plan";
    let mine = dir.join(name);
    std::fs::create_dir_all(&mine).unwrap();
    std::fs::write(mine.join("SKILL.md"), "mine").unwrap();
    std::fs::write(mine.join("notes.md"), "mine too").unwrap();
    let mut hall = links(name);
    hall.own.insert(name.to_owned());
    let is_untouched = || {
        std::fs::read_to_string(mine.join("SKILL.md")).unwrap() == "mine"
            && mine.join("notes.md").exists()
    };

    let changes = materialise(dir, &hall).unwrap();
    assert!(
        changes
            .iter()
            .any(|change| change.dir_name == name && change.change == Change::Kept)
    );
    assert!(is_untouched());
    assert!(
        inspect(dir, false, &hall)
            .unwrap()
            .iter()
            .all(|inspection| inspection.path != mine)
    );

    remove(dir, &hall).unwrap();
    assert!(is_untouched());
}
