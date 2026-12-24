#![allow(clippy::expect_used, clippy::unwrap_used)]

use super::*;
use crate::action::global::fixture::{Machine, from};

#[test]
fn a_downloaded_skill_change_is_detected() {
    let machine = Machine::new();
    crate::action::global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    let layout = machine.layout();
    fs::write_text(
        &layout
            .download("lint", crate::action::global::fixture::OLD)
            .join("rules.md"),
        "edited",
    )
    .unwrap();

    let global = Global::read(&machine.ctx).unwrap();

    assert_eq!(
        global.changed().unwrap().get("lint"),
        Some(&layout.download("lint", crate::action::global::fixture::OLD))
    );
}
