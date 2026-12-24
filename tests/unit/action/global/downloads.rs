#![allow(clippy::expect_used, clippy::unwrap_used)]

use super::*;
use crate::action::global::fixture::{Machine, OLD, from};
use crate::action::global::{RemoveInput, State, detach, doctor, list, remove, status, update};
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

fn changed(global: &Global) -> BTreeMap<String, Utf8PathBuf> {
    let skills = global.skills().unwrap();
    global.scan(&skills).unwrap().changed(&skills)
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
        changed(&global).get("lint"),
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
    let changed = changed(&global);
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
fn a_folder_in_use_that_cannot_be_read_is_reported() {
    // 000 hides the list of versions; 444 lists them but hides what they are.
    for mode in [0o000, 0o444] {
        let machine = Machine::new();
        crate::action::global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint")))
            .unwrap();
        let layout = machine.layout();
        let folder = layout.downloads("lint");
        let link = machine.home.join(".claude/skills/lint");
        let linked = fs::read_symlink(&link).unwrap();
        chmod(&folder, mode);
        if fs::is_real_dir(&layout.download("lint", OLD)).is_ok() {
            chmod(&folder, 0o755);
            return;
        }
        let named = || "lint".to_owned();

        let listed = list(&machine.ctx);
        let shown = status(&machine.ctx);
        let examined = doctor(&machine.ctx);
        let updated = update(&machine.ctx, &UpdateInput { skills: Vec::new() });
        let removed = remove(&machine.ctx, &RemoveInput { skill: named() });
        let detached = detach(&machine.ctx, &DetachInput { skill: named() });
        chmod(&folder, 0o755);

        let code = "skill.global.download_unreadable";
        for report in [
            listed.map(|r| (r.value.0.skills, r.warnings)),
            shown.map(|r| (r.value.view.skills, r.warnings)),
        ] {
            let (skills, warnings) = report.unwrap();
            assert_eq!(skills.first().map(|s| s.state), Some(State::Unreadable));
            assert_eq!(warnings.iter().map(|w| w.code).collect::<Vec<_>>(), [code]);
        }
        let problems = examined.unwrap().value.problems;
        assert_eq!(problems.iter().map(|p| p.code).collect::<Vec<_>>(), [code]);
        assert!(!updated.unwrap().warnings.is_empty());
        let refused = [removed.unwrap_err().code, detached.unwrap_err().code];
        assert!(
            refused.iter().all(|code| code.starts_with("fs.")),
            "{refused:?}"
        );
        assert_eq!(fs::read_symlink(&link).unwrap(), linked);
        assert!(fs::is_file(&layout.skill("lint").join("SKILL.md")).unwrap());
    }
}

#[test]
fn an_orphan_an_agent_links_to_keeps_its_link_when_it_cannot_be_read() {
    let machine = Machine::new();
    crate::action::global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    let layout = machine.layout();
    fs::remove_path(&layout.skill("lint")).unwrap();
    let folder = layout.downloads("lint");
    let link = machine.home.join(".claude/skills/lint");
    let linked = fs::read_symlink(&link).unwrap();
    chmod(&folder, 0o000);
    if fs::read_dir(&folder).is_ok() {
        chmod(&folder, 0o755);
        return;
    }

    let listed = list(&machine.ctx);
    let relinked = Global::write(&machine.ctx).and_then(|global| global.link());
    let detached = detach(
        &machine.ctx,
        &DetachInput {
            skill: "lint".to_owned(),
        },
    );
    chmod(&folder, 0o755);

    let listed = listed.unwrap().value.0.skills;
    assert_eq!(listed.first().map(|s| s.state), Some(State::Unreadable));
    assert_eq!(relinked.unwrap().len(), 1);
    assert_eq!(detached.unwrap_err().code, "fs.read_dir_failed");
    assert_eq!(fs::read_symlink(&link).unwrap(), linked);
}
