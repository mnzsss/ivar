#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use super::*;
use crate::action::Ctx;
use crate::action::global::Global;
use crate::action::global::fixture::{Machine, OLD, from};
use crate::action::skill::toggle::ToggleInput;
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

fn rendered(value: &impl WriteHuman) -> String {
    let mut text = Vec::new();
    value.write_human(&mut text).unwrap();
    String::from_utf8(text).unwrap()
}

fn add(machine: &Machine, repo: &str, path: Option<&str>) {
    crate::action::global::add(&machine.ctx, &from(repo, path)).unwrap();
}

#[test]
fn each_skill_says_where_it_comes_from_and_what_the_agents_have() {
    let machine = Machine::new();
    add(&machine, "owner/toolkit", Some("skills/lint"));
    add(&machine, "owner/toolkit", Some("skills/fmt"));
    add(&machine, "owner/humanizer", None);
    machine.author("mine");
    machine.author("off");
    crate::action::global::disable(
        &machine.ctx,
        &ToggleInput {
            skill: "off".into(),
        },
    )
    .unwrap();
    let layout = machine.layout();
    machine.edit("lint", "rules.md", "edited");
    machine.edit("humanizer", "notes.md", "edited");
    fs::remove_path(&layout.skill("humanizer")).unwrap();
    fs::remove_path(&layout.download("fmt", OLD)).unwrap();
    fs::ensure_dir(&layout.skill("broken")).unwrap();

    let report = status(&machine.ctx).unwrap();

    assert_eq!(
        rendered(&report.value),
        format!(
            "Global skills in {}:\n  \
             [?] broken (cannot be read)\n  \
             [E] fmt (owner/toolkit at aaaaaaa, not downloaded)\n  \
             [?] humanizer (no longer in the repository, kept with your changes)\n  \
             [E] lint (owner/toolkit at aaaaaaa, changed on this machine)\n  \
             [A] mine\n  \
             [A] off (disabled)\n\
             Agents: claude-code.\n",
            layout.root()
        )
    );
}

#[test]
fn a_skill_of_github_is_described_by_what_the_agents_read() {
    let machine = Machine::new();
    add(&machine, "owner/toolkit", Some("skills/lint"));
    let described = || {
        list(&machine.ctx).unwrap().value.0.skills[0]
            .description
            .clone()
    };

    assert_eq!(described(), "from upstream");
    fs::remove_path(&machine.layout().download("lint", OLD)).unwrap();
    assert_eq!(described(), "External skill from owner/toolkit");
}

#[test]
fn a_hall_is_shown_even_when_the_global_skills_cannot_be_read() {
    let machine = Machine::new();
    let (_hall, ctx) = machine.hall();
    fs::ensure_dir(&machine.layout().settings()).unwrap();
    fs::write_text(&machine.layout().config(), "{").unwrap();

    let report = crate::action::skill::list::list(&ctx).unwrap();

    assert_eq!(report.value.skills[0].id.as_str(), "audit");
    assert!(report.value.global.is_none());
    assert!(rendered(&report.value).contains("Reviews code."));
    assert_eq!(report.warnings.len(), 1);
    assert_eq!(report.warnings[0].code, "skill.global.unreadable");
    assert!(report.warnings[0].is_advisory());
}

#[test]
fn a_name_in_both_roots_of_a_hall_is_told_once() {
    let machine = Machine::new();
    let (_hall, ctx) = machine.hall();
    let local = crate::store::layout::Layout::at(ctx.cwd.clone())
        .hall_skills_local()
        .join("audit");
    fs::ensure_dir(&local).unwrap();
    fs::write_text(
        &local.join("SKILL.md"),
        "---\nname: audit\ndescription: Reviews locally.\n---\n",
    )
    .unwrap();
    machine.author("audit");

    let report = crate::action::skill::list::list(&ctx).unwrap();

    assert_eq!(
        report.warnings.iter().map(|w| w.code).collect::<Vec<_>>(),
        ["skill.duplicate_name"]
    );
    let text = rendered(&report.value);
    let rows = ["Reviews code.", "Reviews locally.", "Does audit."].map(|row| text.find(row));
    assert!(rows.iter().all(Option::is_some), "{text}");
    assert!(rows.is_sorted(), "{text}");
}

#[test]
fn a_skill_no_agent_gets_is_not_called_ready() {
    let machine = Machine::new();
    machine.author("leak");
    let outside = machine.home.join("outside.md");
    fs::write_text(&outside, "outside").unwrap();
    fs::create_symlink(&outside, &machine.layout().skill("leak").join("out.md")).unwrap();

    let text = rendered(&status(&machine.ctx).unwrap().value);
    let problems = crate::action::global::doctor(&machine.ctx)
        .unwrap()
        .value
        .problems;

    assert!(text.contains("[A] leak (not safe to install)\n"), "{text}");
    assert!(
        problems
            .iter()
            .any(|p| p.code == "skill.global.unsafe_link" && p.subject == "leak"),
        "{problems:?}"
    );
}

/// The top-level keys of the JSON of `list`, `status` and `doctor` in a hall.
fn hall_keys(ctx: &Ctx) -> [BTreeSet<String>; 3] {
    let keys = |value: serde_json::Value| {
        value
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<BTreeSet<_>>()
    };
    let list = crate::action::skill::list::list(ctx).unwrap().value;
    let status = crate::action::skill::status::status(ctx).unwrap().value;
    let doctor = crate::action::skill::doctor::doctor(ctx).unwrap().value;
    [
        keys(serde_json::to_value(list).unwrap()),
        keys(serde_json::to_value(status).unwrap()),
        keys(serde_json::to_value(doctor).unwrap()),
    ]
}

#[test]
fn the_json_of_a_hall_keeps_its_fields_and_gains_one() {
    let machine = Machine::new();
    let (_hall, ctx) = machine.hall();
    machine.author("mine");
    let fields: [&[&str]; 3] = [
        &["root", "skills"],
        &["root", "skills"],
        &["root", "count", "problems"],
    ];
    let expected = fields.map(|names| {
        names
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<BTreeSet<_>>()
    });

    assert_eq!(hall_keys(&Ctx::new(ctx.cwd.clone())), expected);
    let with_global = expected.map(|mut keys| {
        keys.insert("global".to_owned());
        keys
    });
    assert_eq!(hall_keys(&ctx), with_global);
}

/// The same context, failing the test if anything is asked of the network.
fn offline(ctx: &Ctx) -> Ctx {
    ctx.clone()
        .with_commit_resolver(|_, _| panic!("a commit was asked for"))
        .with_tarball_fetcher(|_, _| panic!("a download was asked for"))
}

#[test]
fn nothing_is_asked_of_the_network() {
    let machine = Machine::new();
    let (_hall, hall) = machine.hall();
    add(&machine, "owner/toolkit", Some("skills/lint"));
    add(&machine, "owner/toolkit", Some("skills/fmt"));
    // What is missing here is what a command could be tempted to fetch.
    fs::remove_path(&machine.layout().download("fmt", OLD)).unwrap();

    let hall = offline(&hall);
    let listed = crate::action::skill::list::list(&hall).unwrap().value;
    assert_eq!(listed.global.unwrap().skills.len(), 2);
    let shown = crate::action::skill::status::status(&hall).unwrap().value;
    assert_eq!(shown.global.unwrap().view.skills.len(), 2);
    let examined = crate::action::skill::doctor::doctor(&hall).unwrap().value;
    assert_eq!(examined.global.unwrap().len(), 1);

    let ctx = offline(&machine.ctx);
    assert_eq!(list(&ctx).unwrap().value.0.skills.len(), 2);
    assert_eq!(status(&ctx).unwrap().value.view.skills.len(), 2);
    let examined = crate::action::global::doctor(&ctx).unwrap().value;
    assert_eq!(examined.count, 1);
}
