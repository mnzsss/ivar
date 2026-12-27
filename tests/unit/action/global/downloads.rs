#![allow(clippy::expect_used, clippy::unwrap_used)]

use super::*;
use crate::action::global::change::{Change, Done};
use crate::action::global::fixture::{Machine, NEW, OLD, external, from};
use crate::action::global::{State, add, detach, disable, doctor, list, remove, status, update};
use crate::action::skill::detach::DetachInput;
use crate::action::skill::remove::RemoveInput;
use crate::action::skill::toggle::ToggleInput;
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
fn profile_download_preserves_a_native_link_to_another_path_at_the_same_commit() {
    let machine = Machine::new();
    add(&machine.ctx, &from("owner/twins", Some("skills/one/lint"))).unwrap();
    let native = machine.installed("lint");
    let layout = machine.layout();
    let hash_file = layout.download_hash("lint", OLD);
    let legacy_hash = fs::read_text(&hash_file).unwrap();
    assert_eq!(
        fs::read_text(&native.join("which.md")).unwrap().as_deref(),
        Some("one")
    );

    let source = ExternalRef {
        repo: "owner/twins".into(),
        path: "skills/two/lint".into(),
        ..external()
    };
    let global = Global::read(&machine.ctx).unwrap();
    let prepared = global
        .profile_download(&machine.ctx, "lint", &source, true)
        .unwrap();

    assert_eq!(
        fs::read_text(&prepared.join("which.md"))
            .unwrap()
            .as_deref(),
        Some("two")
    );
    assert_eq!(
        fs::read_text(&native.join("which.md")).unwrap().as_deref(),
        Some("one")
    );
    assert_eq!(fs::read_text(&hash_file).unwrap(), legacy_hash);
    assert_eq!(
        global
            .profile_download(&machine.ctx, "lint", &source, false)
            .unwrap(),
        prepared
    );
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
        let named_folder = format!("`{folder}`");
        assert!(
            problems
                .iter()
                .all(|p| p.fix.action.contains(&named_folder))
        );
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

pub(super) fn with_lint() -> Machine {
    let machine = Machine::new();
    add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    machine
}

fn prune(machine: &Machine) {
    let global = Global::write(&machine.ctx).unwrap();
    fs::ensure_dir(&global.layout.staging()).unwrap();
    global.prune().unwrap();
}

/// Download the version at [`NEW`] and point the skill at it, leaving the
/// agents as they are.
fn move_the_pointer(machine: &mut Machine) {
    machine.upstream_moves();
    let global = Global::write(&machine.ctx).unwrap();
    fs::ensure_dir(&global.layout.staging()).unwrap();
    let skills = global.skills().unwrap();
    let Source::External(source) = &skills.get("lint").unwrap().source else {
        unreachable!("lint comes from GitHub");
    };
    let next = global
        .follow(&machine.ctx, &mut GitHub::default(), "lint", source)
        .unwrap()
        .unwrap();
    global.repin("lint", &next).unwrap();
}

fn remove_lint(machine: &Machine) -> Result<(), Failure> {
    let input = RemoveInput {
        skill: "lint".to_owned(),
    };
    remove(&machine.ctx, &input).map(|_| ())
}

#[test]
fn running_a_script_of_a_skill_is_not_a_change_to_it() {
    let machine = with_lint();
    let cache = machine.layout().download("lint", OLD).join("__pycache__");
    fs::ensure_dir(&cache).unwrap();
    fs::write_text(&cache.join("run.pyc"), "compiled").unwrap();

    assert!(changed(&Global::read(&machine.ctx).unwrap()).is_empty());
}

#[test]
fn a_change_outlives_the_skill_in_the_repository() {
    let machine = with_lint();
    let layout = machine.layout();
    machine.edit("lint", "rules.md", "edited");
    fs::remove_path(&layout.skill("lint")).unwrap();

    prune(&machine);
    let issues = Global::write(&machine.ctx).unwrap().link().unwrap();

    assert_eq!(
        issues.iter().map(|i| i.code).collect::<Vec<_>>(),
        ["skill.global.changed"]
    );
    assert!(
        issues
            .iter()
            .all(|i| i.fix.contains("ivar skill detach -g lint"))
    );
    assert!(machine.reads("lint").is_some());

    fs::remove_path(&layout.download("lint", OLD)).unwrap();
    add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();

    assert!(machine.keeps("lint").is_some());
    assert!(machine.reads("lint").is_some());
    assert_eq!(
        fs::read_text(&machine.installed("lint").join("rules.md"))
            .unwrap()
            .as_deref(),
        Some("rules")
    );
}

#[test]
fn a_changed_skill_is_not_removed_and_one_without_changes_leaves_nothing() {
    let machine = with_lint();
    let layout = machine.layout();
    machine.edit("lint", "rules.md", "edited");

    assert_eq!(
        remove_lint(&machine).unwrap_err().code,
        "skill.global.changed"
    );
    assert!(layout.skill("lint").exists());
    assert!(machine.reads("lint").is_some());

    machine.edit("lint", "rules.md", "rules");
    remove_lint(&machine).unwrap();

    assert!(machine.keeps("lint").is_none());
    assert_eq!(
        fs::read_symlink(&machine.installed("lint")).unwrap(),
        fs::SymlinkTarget::Absent
    );
    assert!(!layout.download("lint", OLD).exists());

    let machine = with_lint();
    fs::remove_path(&machine.layout().download("lint", OLD)).unwrap();
    remove_lint(&machine).unwrap();

    assert!(
        fs::read_dir(&machine.layout().all_downloads())
            .unwrap_or_default()
            .is_empty()
    );
}

#[test]
fn a_version_is_kept_until_the_one_that_replaces_it_is_here() {
    let machine = with_lint();
    let mut source = external();
    source.sha = Some(NEW.to_owned());
    {
        let global = Global::write(&machine.ctx).unwrap();
        fs::ensure_dir(&global.layout.staging()).unwrap();
        global.repin("lint", &source).unwrap();
        // With nothing at NEW to link to, the agent stays on OLD.
        global.link().unwrap();
    }

    prune(&machine);

    assert!(!machine.layout().download("lint", NEW).exists());
    assert!(machine.layout().download("lint", OLD).exists());
    assert!(machine.reads("lint").unwrap().contains(OLD));
}

#[test]
fn the_only_version_of_a_skill_that_is_off_waits_for_its_replacement() {
    let machine = with_lint();
    let input = ToggleInput {
        skill: "lint".to_owned(),
    };
    disable(&machine.ctx, &input).unwrap();
    let layout = machine.layout();
    let mut source = external();
    source.sha = Some(NEW.to_owned());
    {
        let global = Global::write(&machine.ctx).unwrap();
        global.repin("lint", &source).unwrap();
    }

    prune(&machine);
    assert!(layout.download("lint", OLD).exists());

    Global::write(&machine.ctx)
        .unwrap()
        .download(
            &machine.ctx,
            &mut Downloads::default(),
            "lint",
            &source,
            NEW,
        )
        .unwrap();
    prune(&machine);
    assert!(!layout.download("lint", OLD).exists());
    assert!(layout.download("lint", NEW).exists());
}

#[test]
fn an_agents_folder_that_cannot_be_read_may_link_to_a_version() {
    let machine = Machine::new();
    fs::write_text(&machine.home.join(".agents"), "a file").unwrap();

    assert!(
        Global::read(&machine.ctx)
            .unwrap()
            .links_into_downloads("lint")
    );
}

#[test]
fn a_version_an_agent_still_reads_is_kept() {
    let mut machine = with_lint();
    move_the_pointer(&mut machine);
    let layout = machine.layout();

    prune(&machine);
    assert!(layout.download("lint", OLD).exists());

    Global::write(&machine.ctx).unwrap().link().unwrap();
    prune(&machine);
    assert!(!layout.download("lint", OLD).exists());
    assert!(machine.reads("lint").unwrap().contains(NEW));
}

#[test]
fn nothing_is_deleted_while_an_agents_folder_cannot_be_read() {
    let mut machine = with_lint();
    move_the_pointer(&mut machine);
    Global::write(&machine.ctx).unwrap().link().unwrap();
    let layout = machine.layout();
    let in_the_way = machine.home.join(".agents");
    fs::write_text(&in_the_way, "a file").unwrap();

    prune(&machine);
    assert!(layout.download("lint", OLD).exists());

    fs::remove_path(&in_the_way).unwrap();
    prune(&machine);
    assert!(!layout.download("lint", OLD).exists());
}

#[test]
fn content_ivar_cannot_vouch_for_counts_as_changed() {
    let machine = with_lint();
    add(&machine.ctx, &from("owner/toolkit", Some("skills/fmt"))).unwrap();
    let hash_file = machine.layout().download_hash("lint", OLD);
    let names = || {
        changed(&Global::read(&machine.ctx).unwrap())
            .into_keys()
            .collect::<Vec<_>>()
    };

    fs::remove_path(&hash_file).unwrap();
    assert_eq!(names(), ["lint"]);
    fs::ensure_dir(&hash_file).unwrap();
    assert_eq!(names(), ["lint"]);
    assert!(machine.reads("fmt").is_some());
}

#[test]
fn a_version_with_a_link_out_of_it_counts_as_changed() {
    let machine = with_lint();
    let rules = machine.layout().download("lint", OLD).join("rules.md");
    let outside = machine.home.join("outside.md");
    fs::write_text(&outside, "rules").unwrap();
    fs::remove_path(&rules).unwrap();
    fs::create_symlink(&outside, &rules).unwrap();

    let global = Global::read(&machine.ctx).unwrap();

    assert_eq!(changed(&global).keys().collect::<Vec<_>>(), ["lint"]);
}

#[test]
fn a_download_does_not_look_behind_a_link_that_leads_out() {
    let machine = with_lint();
    let rules = machine.layout().download("lint", OLD).join("rules.md");
    let outside = machine.home.join("outside.md");
    fs::write_text(&outside, "rules").unwrap();
    fs::remove_path(&rules).unwrap();
    fs::create_symlink(&outside, &rules).unwrap();
    let global = Global::write(&machine.ctx).unwrap();
    fs::ensure_dir(&global.layout.staging()).unwrap();
    let mut source = external();
    source.path = "skills/fmt".to_owned();

    global
        .download(
            &machine.ctx,
            &mut Downloads::default(),
            "lint",
            &source,
            OLD,
        )
        .unwrap();

    assert_eq!(
        fs::read_symlink(&rules).unwrap(),
        fs::SymlinkTarget::Target(outside)
    );
    assert_eq!(changed(&global).keys().collect::<Vec<_>>(), ["lint"]);
}

#[test]
fn a_folder_that_is_no_version_is_left_alone() {
    let machine = with_lint();
    let layout = machine.layout();
    let copy = layout.downloads("lint").join(format!("{OLD} copy"));
    fs::ensure_dir(&copy).unwrap();
    fs::write_text(&copy.join("SKILL.md"), "mine").unwrap();
    let looped = layout.downloads("loop");
    fs::create_symlink(&looped, &looped).unwrap();

    assert!(changed(&Global::read(&machine.ctx).unwrap()).is_empty());
    prune(&machine);

    assert_eq!(
        fs::read_text(&copy.join("SKILL.md")).unwrap().as_deref(),
        Some("mine")
    );
    assert_eq!(
        fs::read_symlink(&looped).unwrap(),
        fs::SymlinkTarget::Target(looped.clone())
    );
}

#[test]
fn a_cleanup_that_fails_is_told_and_does_not_fail_the_command() {
    let machine = Machine::new();
    let global = Global::write(&machine.ctx).unwrap();
    let layout = machine.layout();
    let unused = unused_version(&layout, "aaa");
    fs::write_text(&layout.staging(), "a file").unwrap();

    let report = global.finish(Change::Updated, Done::default()).unwrap();

    assert!(report.is_clean());
    assert_eq!(
        report
            .warnings
            .iter()
            .map(|w| w.subject.as_str())
            .collect::<Vec<_>>(),
        [layout.all_downloads().as_str()]
    );
    assert!(unused.exists());
}

#[test]
fn a_pointer_that_vanished_is_not_written_again() {
    let machine = with_lint();
    let global = Global::write(&machine.ctx).unwrap();
    let folder = machine.layout().skill("lint");
    fs::remove_path(&folder).unwrap();

    let error = global.repin("lint", &external()).unwrap_err();

    assert_eq!(error.code, "skill.missing_file");
    assert_eq!(
        fs::read_symlink(&folder).unwrap(),
        fs::SymlinkTarget::Absent
    );
}
