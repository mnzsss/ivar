//! Global skills survive an interrupted command.

use super::support::{home, run_ok};
use crate::common::hall_root;

#[test]
fn global_skill_made_again_after_an_interrupted_removal_is_removed() {
    let (_guard, root) = hall_root();
    let home = home(&root);
    std::fs::create_dir_all(&home).unwrap();
    run_ok(
        &root,
        &["skill", "create", "notes", "-g", "--description", "Notes"],
    );
    let global = home.join(".ivar/global");
    // What a removal leaves when it stops before deleting what it moved away.
    let left = global.join("staging/removed-notes");
    std::fs::create_dir_all(&left).unwrap();
    std::fs::write(left.join("SKILL.md"), "old").unwrap();

    run_ok(&root, &["skill", "remove", "notes", "-g"]);

    assert!(!global.join("repo/skills/notes").exists());
    assert!(!left.exists());
}
