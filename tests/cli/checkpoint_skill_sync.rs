//! The shipped `/ivar-save-feature-progress` skill reaches the hall's provider like
//! every shipped skill.

#![allow(clippy::unwrap_used)]

use crate::common::{hall_root, ivar};

#[test]
fn sync_materialises_the_checkpoint_skill() {
    let (_guard, root) = hall_root();
    ivar()
        .current_dir(&root)
        .args(["init", "--provider", "claude-code"])
        .assert()
        .code(0);
    ivar().current_dir(&root).arg("sync").assert().code(0);

    let skill =
        std::fs::read_to_string(root.join(".claude/skills/ivar-save-feature-progress/SKILL.md"))
            .unwrap();
    assert!(
        skill.contains("name: ivar-save-feature-progress"),
        "{skill}"
    );
    assert!(
        skill.contains("ivar feature execute pause <feature> --summary"),
        "{skill}"
    );
}
