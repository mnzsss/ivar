#![allow(clippy::expect_used, clippy::unwrap_used)]

use super::*;
use crate::action::global::fixture::{Machine, NEW, OLD, from, pack, upstream_skill};
use crate::action::skill::update::UpdateInput;
use crate::error::Failure;
use crate::infra::fs;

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

#[test]
fn an_orphan_that_cannot_be_read_is_not_reported_as_unknown() {
    use std::os::unix::fs::PermissionsExt;
    let machine = Machine::new();
    crate::action::global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    let layout = machine.layout();
    crate::infra::fs::remove_path(&layout.skill("lint")).unwrap();
    let folder = layout.downloads("lint");
    let chmod = |mode| {
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    chmod(0o000);
    if crate::infra::fs::read_dir(&folder).is_ok() {
        chmod(0o755);
        return;
    }

    let updated = update(
        &machine.ctx,
        &UpdateInput {
            skills: vec!["lint".to_owned()],
        },
    );
    chmod(0o755);

    let warnings = updated.unwrap().warnings;
    assert_eq!(
        warnings.iter().map(|w| w.code).collect::<Vec<_>>(),
        ["skill.update.download_failed"]
    );
}

fn with(sources: &[(&str, Option<&str>)]) -> Machine {
    let machine = Machine::new();
    for (repo, path) in sources {
        crate::action::global::add(&machine.ctx, &from(repo, *path)).unwrap();
    }
    machine
}

fn named(ids: &[&str]) -> UpdateInput {
    UpdateInput {
        skills: ids.iter().map(|id| (*id).to_owned()).collect(),
    }
}

fn ids(report: &crate::error::Report<GlobalChange>) -> Vec<&str> {
    report.value.skills.iter().map(|s| s.id.as_str()).collect()
}

fn warned<T>(report: &crate::error::Report<T>) -> Vec<(&'static str, &str)> {
    report
        .warnings
        .iter()
        .map(|w| (w.code, w.subject.as_str()))
        .collect()
}

#[test]
fn a_skill_somebody_changed_stays_and_the_others_move() {
    let mut machine = with(&[
        ("owner/toolkit", Some("skills/lint")),
        ("owner/toolkit", Some("skills/fmt")),
    ]);
    machine.edit("lint", "rules.md", "edited");
    let pointer = machine.keeps("lint");
    machine.upstream_moves();

    let report = update(&machine.ctx, &named(&[])).unwrap();

    assert_eq!(ids(&report), ["fmt"]);
    assert_eq!(warned(&report), [("skill.global.changed", "lint")]);
    assert_eq!(machine.keeps("lint"), pointer);
    assert_eq!(
        fs::read_text(&machine.installed("lint").join("rules.md"))
            .unwrap()
            .as_deref(),
        Some("edited")
    );
    assert!(machine.reads("fmt").unwrap().contains(NEW));
}

#[test]
fn what_cannot_be_updated_is_told_and_does_not_stop_the_others() {
    let mut machine = with(&[
        ("owner/humanizer", None),
        ("owner/toolkit", Some("skills/lint")),
    ]);
    machine.author("mine");
    machine.ctx = machine.ctx.clone().with_commit_resolver(|repo, _| {
        if repo == "owner/humanizer" {
            Err(Failure::failed("github.not_found", "not found"))
        } else {
            Ok(NEW.to_owned())
        }
    });

    let report = update(
        &machine.ctx,
        &named(&["humanizer", "lint", "mine", "nobody", "lint"]),
    )
    .unwrap();

    assert_eq!(ids(&report), ["lint"]);
    assert_eq!(
        warned(&report),
        [
            ("skill.update.authored_noop", "mine"),
            ("skill.update.not_found", "nobody"),
            ("skill.update.download_failed", "humanizer"),
        ]
    );
    assert!(machine.reads("humanizer").unwrap().contains(OLD));
}

/// The repository after its author moved `lint` somewhere else.
fn moved_away(_: &str, _: &str) -> Result<Vec<u8>, Failure> {
    pack(|base| {
        fs::ensure_dir(&base.join("skills/lint")).unwrap();
        fs::write_text(&base.join("skills/lint/notes.md"), "moved").unwrap();
    })
}

#[test]
fn a_skill_its_author_moved_away_stays_at_the_version_it_had() {
    let mut machine = with(&[("owner/toolkit", Some("skills/lint"))]);
    let pointer = machine.keeps("lint");
    machine.upstream_moves();
    machine.ctx = machine.ctx.clone().with_tarball_fetcher(moved_away);

    let report = update(&machine.ctx, &named(&[])).unwrap();

    assert_eq!(warned(&report), [("skill.update.download_failed", "lint")]);
    assert_eq!(machine.keeps("lint"), pointer);
    assert!(machine.reads("lint").unwrap().contains(OLD));
}

/// A category that gets `html` at [`NEW`].
fn grown(_: &str, commit: &str) -> Result<Vec<u8>, Failure> {
    pack(|base| {
        upstream_skill(&base.join("skills/web/css"), "css", commit);
        if commit == NEW {
            upstream_skill(&base.join("skills/web/html"), "html", commit);
        }
    })
}

/// A category that gets `html` at [`NEW`], and `evil`, which leads outside.
fn grown_badly(repo: &str, commit: &str) -> Result<Vec<u8>, Failure> {
    if commit != NEW {
        return grown(repo, commit);
    }
    pack(|base| {
        for id in ["css", "evil", "html"] {
            upstream_skill(&base.join("skills/web").join(id), id, commit);
        }
        fs::create_symlink(
            &camino::Utf8PathBuf::from("/etc/hosts"),
            &base.join("skills/web/evil/hosts.md"),
        )
        .unwrap();
    })
}

/// A machine that has the category `web` of the repository `fetch` serves.
fn with_web(fetch: crate::action::TarballFetcher) -> Machine {
    let mut machine = Machine::new();
    machine.ctx = machine.ctx.clone().with_tarball_fetcher(fetch);
    let mut input = from("owner/grouped", None);
    input.categories.push("web".to_owned());
    crate::action::global::add(&machine.ctx, &input).unwrap();
    machine
}

#[test]
fn a_skill_new_in_a_chosen_category_comes_when_the_repository_moves() {
    let mut machine = with_web(grown);
    machine.upstream_moves();

    let report = update(&machine.ctx, &named(&[])).unwrap();

    assert_eq!(report.value.added, ["html"]);
    assert!(
        machine
            .keeps("html")
            .unwrap()
            .contains("  categories:\n  - web")
    );

    fs::remove_path(&machine.layout().skill("html")).unwrap();
    let next = update(&machine.ctx, &named(&[])).unwrap();

    assert!(next.value.added.is_empty());
    assert!(machine.keeps("html").is_none());
}

#[test]
fn one_new_skill_that_cannot_be_installed_does_not_stop_the_others() {
    let mut machine = with_web(grown_badly);
    {
        let mut global = Global::write(&machine.ctx).unwrap();
        let mut config = global.config.clone();
        config.disabled.insert("html".to_owned());
        global.configure(config).unwrap();
    }
    machine.upstream_moves();

    let report = update(&machine.ctx, &named(&[])).unwrap();

    assert_eq!(report.value.added, ["html"]);
    assert_eq!(
        warned(&report),
        [("skill.update.categories_failed", "evil")]
    );
    assert!(machine.reads("html").unwrap().contains(NEW));
    assert!(machine.keeps("evil").is_none());
}

#[test]
fn changes_kept_without_a_pointer_are_told_by_name() {
    let machine = with(&[("owner/toolkit", Some("skills/lint"))]);
    machine.edit("lint", "rules.md", "edited");
    fs::remove_path(&machine.layout().skill("lint")).unwrap();

    let report = update(&machine.ctx, &named(&["lint"])).unwrap();

    assert_eq!(warned(&report), [("skill.global.changed", "lint")]);
}

#[test]
fn a_new_skill_that_no_agent_gets_is_told() {
    let mut machine = with_web(grown);
    fs::ensure_dir(&machine.installed("html")).unwrap();
    machine.upstream_moves();

    let report = update(&machine.ctx, &named(&[])).unwrap();

    assert_eq!(report.value.added, ["html"]);
    assert_eq!(warned(&report), [("skill.global.name_taken", "html")]);
}

#[test]
fn skills_already_up_to_date_are_counted_and_not_listed() {
    let machine = with(&[
        ("owner/toolkit", Some("skills/lint")),
        ("owner/toolkit", Some("skills/fmt")),
    ]);

    let report = update(&machine.ctx, &named(&[])).unwrap();

    let mut text = Vec::new();
    crate::error::WriteHuman::write_human(&report.value, &mut text).unwrap();
    assert_eq!(
        String::from_utf8(text).unwrap(),
        "2 global skill(s) already up to date.\n"
    );
    assert_eq!(report.value.unchanged, ["fmt", "lint"]);
}
