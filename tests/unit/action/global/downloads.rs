#![allow(clippy::expect_used, clippy::unwrap_used)]

use super::*;
use crate::action::global::fixture::{Machine, OLD, from};
use crate::action::global::{State, detach, doctor, list, status, update};
use crate::action::skill::detach::DetachInput;
use crate::action::skill::update::UpdateInput;

/// Put a version no skill uses in `downloads/<id>/`, as it was downloaded.
fn unused_version(layout: &crate::store::layout::GlobalLayout, id: &str) -> Utf8PathBuf {
    let dir = layout.download(id, OLD);
    fs::ensure_dir(&dir).unwrap();
    fs::write_text(&dir.join("SKILL.md"), "content").unwrap();
    let digest = hash::contents(&dir).unwrap();
    fs::write_text(&layout.download_hash(id, OLD), &format!("{digest}\n\n")).unwrap();
    dir
}

fn chmod(path: &Utf8Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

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

#[test]
fn a_folder_that_cannot_be_listed_does_not_stop_the_others() {
    let machine = Machine::new();
    crate::action::global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    let layout = machine.layout();
    let kept = unused_version(&layout, "odd");
    let odd = layout.downloads("odd");
    chmod(&odd, 0o000);
    if fs::read_dir(&odd).is_ok() {
        chmod(&odd, 0o755);
        return;
    }

    let listed = list(&machine.ctx);
    let shown = status(&machine.ctx);
    let examined = doctor(&machine.ctx);
    let updated = update(&machine.ctx, &UpdateInput { skills: Vec::new() });
    chmod(&odd, 0o755);

    let listed = listed.unwrap().value.0.skills;
    assert_eq!(listed.first().map(|s| s.state), Some(State::Ready));
    let shown = shown.unwrap().value.view.skills;
    assert_eq!(shown.first().map(|s| s.state), Some(State::Ready));
    assert_eq!(examined.unwrap().value.count, 0);
    assert!(updated.unwrap().warnings.is_empty());
    assert!(fs::is_file(&kept.join("SKILL.md")).unwrap());
    assert!(fs::is_file(&layout.download_hash("odd", OLD)).unwrap());
}

#[test]
fn a_version_belongs_to_the_skill_the_disk_takes_it_for() {
    let ids = ["Lint".to_owned()];
    assert_eq!(
        owner("lint", &ids, |id| id.eq_ignore_ascii_case("lint")),
        "Lint"
    );
    assert_eq!(owner("lint", &ids, |id| id == "lint"), "lint");
    let both = ["Lint".to_owned(), "lint".to_owned()];
    assert_eq!(owner("lint", &both, |_| true), "lint");

    let machine = Machine::new();
    crate::action::global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    let layout = machine.layout();
    fs::rename(&layout.skill("lint"), &layout.skill("Lint")).unwrap();
    // The agent's link would keep the version whatever its name is.
    fs::remove_file(&machine.home.join(".claude/skills/lint")).unwrap();
    let one_folder =
        fs::is_same_entry(&layout.downloads("Lint"), &layout.downloads("lint")).unwrap();
    let global = Global::write(&machine.ctx).unwrap();
    fs::ensure_dir(&layout.staging()).unwrap();

    global.prune().unwrap();

    let version = layout.download("lint", OLD);
    assert_eq!(fs::is_real_dir(&version).unwrap(), one_folder);
    if !one_folder {
        return;
    }
    let states = || {
        let view = status(&machine.ctx).unwrap().value.view;
        view.skills
            .into_iter()
            .map(|skill| (skill.id, skill.state))
            .collect::<Vec<_>>()
    };
    assert_eq!(states(), [("Lint".to_owned(), State::Ready)]);
    fs::write_text(&version.join("rules.md"), "edited").unwrap();
    assert_eq!(states(), [("Lint".to_owned(), State::Changed)]);
    let changed = global.changed().unwrap();
    assert_eq!(changed.keys().collect::<Vec<_>>(), ["Lint"]);
}

#[test]
fn a_version_that_cannot_be_deleted_does_not_hold_the_others() {
    let machine = Machine::new();
    let global = Global::write(&machine.ctx).unwrap();
    let layout = machine.layout();
    fs::ensure_dir(&layout.staging()).unwrap();
    let held = unused_version(&layout, "aaa");
    let free = unused_version(&layout, "bbb");
    let folder = layout.downloads("aaa");
    chmod(&folder, 0o555);
    let probe = folder.join("probe");
    if fs::write_text(&probe, "").is_ok() {
        chmod(&folder, 0o755);
        return;
    }

    let pruned = global.prune();
    chmod(&folder, 0o755);

    assert!(pruned.is_err());
    assert!(fs::is_real_dir(&held).unwrap());
    assert!(!fs::is_real_dir(&free).unwrap());
}

#[test]
fn detaching_a_skill_whose_folder_cannot_be_listed_reports_the_disk() {
    let machine = Machine::new();
    crate::action::global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    let folder = machine.layout().downloads("lint");
    chmod(&folder, 0o000);
    if fs::read_dir(&folder).is_ok() {
        chmod(&folder, 0o755);
        return;
    }

    let detached = detach(
        &machine.ctx,
        &DetachInput {
            skill: "lint".to_owned(),
        },
    );
    chmod(&folder, 0o755);

    assert_eq!(detached.unwrap_err().code, "fs.read_dir_failed");
}
