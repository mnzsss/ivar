#![allow(clippy::expect_used, clippy::unwrap_used)]

use super::*;
use crate::action::global::fixture::{Machine, NEW, OLD, from};
use crate::action::skill::update::UpdateInput;

#[test]
fn a_global_skill_already_at_its_pin_is_unchanged() {
    let machine = Machine::new();
    crate::action::global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();

    let result = update(&machine.ctx, &UpdateInput { skills: Vec::new() }).unwrap();

    assert_eq!(result.value.change, Change::Updated);
    assert_eq!(result.value.unchanged, ["lint"]);
    assert!(result.value.skills.is_empty());
}

#[test]
fn update_moves_the_pin_and_content_together_and_keeps_other_pointer_fields() {
    let machine = Machine::new();
    crate::action::global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    let pointer = machine.layout().skill("lint").join("SKILL.md");
    let original = crate::infra::fs::read_text(&pointer).unwrap().unwrap();
    crate::infra::fs::write_text(
        &pointer,
        &original.replace("source:\n", "license: MIT # mine\nsource:\n"),
    )
    .unwrap();

    let unchanged = update(&machine.ctx, &UpdateInput { skills: Vec::new() }).unwrap();
    assert_eq!(unchanged.value.unchanged, ["lint"]);

    let moved = machine
        .ctx
        .clone()
        .with_commit_resolver(|_, _| Ok(NEW.to_owned()));
    let updated = update(&moved, &UpdateInput { skills: Vec::new() }).unwrap();
    let pointer_text = crate::infra::fs::read_text(&pointer).unwrap().unwrap();
    assert_eq!(
        updated
            .value
            .skills
            .iter()
            .map(|skill| skill.id.as_str())
            .collect::<Vec<_>>(),
        ["lint"]
    );
    assert!(pointer_text.contains("license: MIT # mine"));
    assert!(
        pointer_text.contains(&format!("sha: '{NEW}'"))
            || pointer_text.contains(&format!("sha: \"{NEW}\""))
    );
    assert!(!machine.layout().download("lint", OLD).exists());
    assert!(
        machine
            .layout()
            .download("lint", NEW)
            .join("SKILL.md")
            .exists()
    );
}
