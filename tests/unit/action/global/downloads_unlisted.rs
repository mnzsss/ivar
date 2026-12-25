#![allow(clippy::expect_used, clippy::unwrap_used)]

//! A `downloads/` that cannot be listed.

use super::tests::with_lint;
use super::*;
use crate::action::global::fixture::Machine;

/// Put a file where `downloads/` was, so that it cannot be listed.
fn block_downloads(machine: &Machine) {
    let root = machine.layout().all_downloads();
    fs::rename(&root, &machine.home.join("elsewhere")).unwrap();
    fs::write_text(&root, "a file").unwrap();
}

#[test]
fn downloads_that_cannot_be_listed_leave_the_links_as_they_are() {
    // The second time, the link is all that is left of the skill.
    for orphan in [false, true] {
        let machine = with_lint();
        let link = machine.installed("lint");
        let linked = fs::read_symlink(&link).unwrap();
        if orphan {
            fs::remove_path(&machine.layout().skill("lint")).unwrap();
        }
        block_downloads(&machine);

        let issues = Global::write(&machine.ctx).unwrap().link().unwrap();

        assert_eq!(fs::read_symlink(&link).unwrap(), linked);
        assert_eq!(
            issues
                .iter()
                .map(|issue| (issue.code, issue.subject.as_str()))
                .collect::<Vec<_>>(),
            [("skill.global.download_unreadable", "lint")]
        );
    }
}

#[test]
fn the_fix_names_the_folder_that_cannot_be_read() {
    let machine = with_lint();
    block_downloads(&machine);

    let issues = Global::write(&machine.ctx).unwrap().link().unwrap();

    let fix = issues
        .iter()
        .find(|issue| issue.subject == "lint")
        .map(|issue| issue.fix.as_str())
        .unwrap();
    let downloads = format!("{}`", machine.layout().all_downloads());
    assert!(fix.contains(&downloads), "{fix}");
}
