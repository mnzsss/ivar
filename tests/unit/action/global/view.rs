#![allow(clippy::expect_used, clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use crate::action::Ctx;
use crate::action::global::Global;
use crate::infra::fs;
use crate::test_support::canonical_temp_dir;

#[test]
fn a_machine_that_never_had_global_skills_stays_without_any_file() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = Ctx::new(home.clone()).with_home(Some(home.clone()));
    let view = Global::read(&ctx).unwrap().view().unwrap().0;
    assert!(view.skills.is_empty());
    assert!(!home.join(".ivar").exists());
}

#[test]
fn an_unavailable_home_has_no_global_view_beside_a_hall() {
    let mut warnings = Vec::new();
    let result = view_beside_hall(&Ctx::new("/hall"), [], &mut warnings);
    assert!(result.is_none());
    assert!(warnings.is_empty());
}

#[test]
fn a_hall_shows_its_skills_and_the_global_ones() {
    let (_guard, hall) = crate::test_support::seeded_hall();
    let (_home_guard, home) = canonical_temp_dir();
    let ctx = Ctx::new(hall.clone()).with_home(Some(home));
    crate::action::global::create(
        &ctx,
        &crate::action::skill::create::CreateInput {
            id: "lint".into(),
            description: "Does lint.".into(),
            hall: false,
        },
    )
    .unwrap();

    let listing = crate::action::skill::list::list(&ctx).unwrap();
    assert_eq!(listing.value.global.as_ref().unwrap().skills[0].id, "lint");
    let mut text = Vec::new();
    crate::error::WriteHuman::write_human(&listing.value, &mut text).unwrap();
    let rendered = String::from_utf8(text).unwrap();
    assert!(rendered.contains("Does lint."));
    assert!(rendered.contains("global"));
    let status = crate::action::skill::status::status(&ctx).unwrap();
    assert_eq!(
        status.value.global.as_ref().unwrap().view.skills[0].state,
        State::Ready
    );
}

#[test]
fn a_shared_enabled_name_is_an_advisory_until_disabled() {
    let (_guard, hall) = crate::test_support::seeded_hall();
    let (_home_guard, home) = canonical_temp_dir();
    let layout = crate::store::layout::Layout::at(hall.clone());
    let audit = layout.hall_skills().join("audit");
    fs::ensure_dir(&audit).unwrap();
    fs::write_text(
        &audit.join("SKILL.md"),
        "---\nname: audit\ndescription: Reviews code.\n---\n",
    )
    .unwrap();
    let ctx = Ctx::new(hall).with_home(Some(home));
    crate::action::global::create(
        &ctx,
        &crate::action::skill::create::CreateInput {
            id: "audit".into(),
            description: "Reviews globally.".into(),
            hall: false,
        },
    )
    .unwrap();

    let report = crate::action::skill::status::status(&ctx).unwrap();
    assert!(report.is_clean());
    assert_eq!(report.warnings.len(), 1);
    assert_eq!(report.warnings[0].code, "skill.duplicate_name");
    crate::action::global::disable(
        &ctx,
        &crate::action::skill::toggle::ToggleInput {
            skill: "audit".into(),
        },
    )
    .unwrap();
    let after = crate::action::skill::status::status(&ctx).unwrap();
    assert!(after.warnings.is_empty());
}

#[test]
fn an_empty_machine_has_no_global_diagnostics() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = Ctx::new(home.clone()).with_home(Some(home));
    let report = crate::action::global::doctor(&ctx).unwrap();
    assert_eq!(report.value.count, 0);
    assert!(report.value.problems.is_empty());
}
