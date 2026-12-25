//! What left git stays out of the repository, and one name is sent once,
//! however its accents are written.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use camino::Utf8Path;

use super::*;
use crate::action::global::fixture::{
    Machine, Pair, bare, commit_to, moves, pair, paste, run, separates_accents, skill_text,
};
use crate::infra::fs;
use crate::test_support::{canonical_temp_dir, git};

const FILE: &str = "100644";
const COMPOSED: &str = "\u{e9}";
const DECOMPOSED: &str = "e\u{301}";

fn output(dir: &Utf8Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(["-C", dir.as_str(), "-c", "core.quotepath=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// The files of the skills in the repository.
fn sent_files(remote: &Utf8Path) -> Vec<String> {
    output(
        remote,
        &["ls-tree", "-r", "--name-only", "main", "--", "skills"],
    )
    .lines()
    .map(str::to_owned)
    .collect()
}

fn text(path: &Utf8Path) -> Option<String> {
    fs::read_text(path).ok().flatten()
}

fn exclude(machine: &Machine, line: &str) {
    let file = machine.layout().repo().join(".git/info/exclude");
    let known = text(&file).unwrap_or_default();
    fs::write_text(&file, &format!("{known}{line}\n")).unwrap();
}

fn pending(machine: &Machine) -> Moved {
    Global::read(&machine.ctx)
        .unwrap()
        .pending()
        .unwrap()
        .unwrap()
}

/// `gmail` is on both machines.
fn shared() -> Pair {
    let p = pair();
    p.a.write("gmail", "one");
    run(&p.a);
    run(&p.b);
    p
}

#[test]
fn a_file_taken_out_of_git_is_not_sent_again() {
    let p = pair();
    p.a.write("gmail", "one");
    let skill = p.a.layout().skill("gmail");
    fs::write_text(&skill.join("config.json"), "one").unwrap();
    fs::write_text(&skill.join("notes.md"), "one").unwrap();
    run(&p.a);
    run(&p.b);
    fs::write_text(&skill.join(".gitignore"), "config.json\n").unwrap();
    p.a.repo_git(&["rm", "--quiet", "--cached", "skills/gmail/config.json"]);
    fs::write_text(&skill.join("config.json"), "TOKEN-123").unwrap();
    fs::write_text(&skill.join("notes.md"), "two").unwrap();

    run(&p.a);
    run(&p.b);

    let left = [
        "skills/gmail/.gitignore",
        "skills/gmail/SKILL.md",
        "skills/gmail/notes.md",
    ];
    assert_eq!(sent_files(&p.remote), left);
    let theirs = p.b.layout().skill("gmail");
    assert_eq!(text(&theirs.join("config.json")), None);
    assert_eq!(text(&theirs.join("notes.md")), Some("two".to_owned()));
    assert_eq!(
        text(&skill.join("config.json")),
        Some("TOKEN-123".to_owned())
    );

    fs::write_text(&skill.join("config.json"), "TOKEN-456").unwrap();
    assert!(run(&p.a).sent.is_empty());
    assert_eq!(sent_files(&p.remote), left);
    assert_eq!(
        output(&p.remote, &["log", "--all", "--oneline", "-STOKEN"]),
        ""
    );
}

#[test]
fn the_commands_of_a_conflict_settle_a_skill_git_ignores_here() {
    for keep_mine in [false, true] {
        let p = shared();
        exclude(&p.b, "skills/gmail/");
        p.b.repo_git(&["rm", "--quiet", "-r", "--cached", "skills/gmail"]);
        p.a.write("gmail", "two");
        run(&p.a);
        let failure = sync(&p.b.ctx).unwrap_err();
        assert_eq!(failure.code, "skill.global.ignored_file");
        fs::remove_path(&p.b.layout().skill("gmail")).unwrap();
        let failure = sync(&p.b.ctx).unwrap_err();
        assert_eq!(failure.code, "skill.global.conflict");
        let command = |index: usize| failure.fix_actions[index].command.clone().unwrap();

        paste(&command(0));
        assert!(run(&p.b).sent.is_empty());

        assert_eq!(p.b.keeps("gmail"), Some(skill_text("gmail", "two")));
        if keep_mine {
            paste(&command(1));
            run(&p.b);
            assert!(sent_files(&p.remote).is_empty());
            run(&p.a);
            assert_eq!(p.a.keeps("gmail"), None);
        } else {
            p.a.write("gmail", "three");
            run(&p.a);
            run(&p.b);
            assert_eq!(p.b.keeps("gmail"), Some(skill_text("gmail", "three")));
        }
    }
}

#[test]
fn an_ignored_file_is_not_replaced_by_the_other_way_to_write_its_name() {
    let cases = [
        (
            format!("chave-{COMPOSED}.json"),
            format!("chave-{DECOMPOSED}.json"),
        ),
        (
            format!("pasta-{COMPOSED}/key.json"),
            format!("pasta-{DECOMPOSED}/key.json"),
        ),
        (
            format!("pasta-{COMPOSED}/key.json"),
            format!("pasta-{DECOMPOSED}"),
        ),
    ];
    for (mine, arriving) in cases {
        let p = shared();
        let skill = p.b.layout().skill("gmail");
        let kept = skill.join(&mine);
        fs::ensure_dir(kept.parent().unwrap()).unwrap();
        fs::write_text(&kept, "mine").unwrap();
        exclude(&p.b, &format!("skills/gmail/{mine}"));
        commit_to(
            &p.remote,
            &[
                (FILE, "skills/gmail/SKILL.md", &skill_text("gmail", "one")),
                (FILE, &format!("skills/gmail/{arriving}"), "theirs"),
            ],
        );

        if separates_accents(&p.b.layout().repo()) {
            run(&p.b);
            assert_eq!(text(&skill.join(&arriving)), Some("theirs".to_owned()));
        } else {
            let failure = sync(&p.b.ctx).unwrap_err();
            assert_eq!(failure.code, "skill.global.ignored_file", "{arriving}");
        }
        assert_eq!(text(&kept), Some("mine".to_owned()), "{arriving}");
    }
}

#[test]
fn a_name_that_arrives_with_the_other_accents_is_sent_once() {
    let (_guard, root) = canonical_temp_dir();
    let remote = bare(&root);
    let machine = Machine::new();
    machine.link(&remote);
    let name = format!("skills/gmail/caf{COMPOSED}.md");
    let tree = |note: &str| {
        commit_to(
            &remote,
            &[
                (FILE, "skills/gmail/SKILL.md", &skill_text("gmail", "one")),
                (FILE, &name, note),
            ],
        );
    };
    tree("one");
    run(&machine);
    let repo = machine.layout().repo();
    git(&repo, &["config", "core.precomposeunicode", "false"]);
    let held = repo.join(&name);
    let other = repo.join(format!("skills/gmail/caf{DECOMPOSED}.md"));
    // What a disk does where the two are one name.
    if !fs::exists(&other).unwrap() {
        std::fs::hard_link(&held, &other).unwrap();
    }

    let result = run(&machine);
    assert!(result.sent.is_empty(), "{:?}", result.sent);
    assert!(pending(&machine).is_empty());

    // Written in place: a replaced file would be a second one here.
    std::fs::write(&other, "two").unwrap();
    assert_eq!(run(&machine).sent, moves(&[("gmail", Change::Updated)]));
    assert_eq!(sent_files(&remote), ["skills/gmail/SKILL.md", &name]);
    assert_eq!(output(&remote, &["show", &format!("main:{name}")]), "two");

    tree("three");
    assert_eq!(run(&machine).received, moves(&[("gmail", Change::Updated)]));
    assert_eq!(text(&held), Some("three".to_owned()));
}

#[test]
fn two_ways_to_write_an_accent_are_refused_where_they_are_one_name() {
    let (_guard, root) = canonical_temp_dir();
    let remote = bare(&root);
    let machine = Machine::new();
    machine.link(&remote);
    machine.write("audit", "one");
    run(&machine);
    machine.write("audit", "two");
    let first = format!("skills/audit/{COMPOSED}.md");
    let second = format!("skills/audit/{DECOMPOSED}.md");
    commit_to(
        &remote,
        &[
            (FILE, "skills/audit/SKILL.md", &skill_text("audit", "one")),
            (FILE, &first, "first"),
            (FILE, &second, "second"),
        ],
    );
    let repo = machine.layout().repo();

    if separates_accents(&repo) {
        run(&machine);
        assert_eq!(text(&repo.join(&first)), Some("first".to_owned()));
        assert_eq!(text(&repo.join(&second)), Some("second".to_owned()));
        return;
    }
    // The first refusal commits what changed here; the next one nothing.
    sync(&machine.ctx).unwrap_err();
    let head = machine.head();

    let failure = sync(&machine.ctx).unwrap_err();

    assert_eq!(failure.code, "skill.global.same_name");
    assert_eq!(
        failure.expected.as_deref(),
        Some("names that differ by more than upper and lower case, or how an accent is written")
    );
    assert_eq!(machine.head(), head);
    assert_eq!(machine.keeps("audit"), Some(skill_text("audit", "two")));
}

#[test]
fn a_skill_that_is_removed_leaves_with_an_env_file_somebody_committed() {
    let p = shared();
    let env = p.a.layout().skill("gmail/.env");
    let commit_env = || {
        fs::write_text(&env, "KEY=1").unwrap();
        p.a.repo_git(&["add", "-f", "skills/gmail/.env"]);
        p.a.repo_git(&["commit", "--quiet", "-m", "by hand"]);
        run(&p.a);
    };
    commit_env();
    run(&p.b);
    fs::remove_path(&env).unwrap();
    assert_eq!(pending(&p.a), moves(&[("gmail", Change::Updated)]));
    fs::write_text(&env, "KEY=1").unwrap();

    fs::remove_path(&p.a.layout().skill("gmail")).unwrap();
    assert_eq!(pending(&p.a), moves(&[("gmail", Change::Removed)]));
    run(&p.a);

    assert!(sent_files(&p.remote).is_empty());
    run(&p.b);
    assert!(!fs::exists(&p.b.layout().skill("gmail")).unwrap());
}

#[test]
fn an_env_file_taken_out_of_git_and_left_on_disk_is_waiting() {
    let p = shared();
    let env = p.a.layout().skill("gmail/.env");
    fs::write_text(&env, "KEY=1").unwrap();
    p.a.repo_git(&["add", "-f", "skills/gmail/.env"]);
    p.a.repo_git(&["commit", "--quiet", "-m", "by hand"]);
    run(&p.a);
    run(&p.b);
    fs::write_text(&env, "KEY=2").unwrap();
    assert!(pending(&p.a).is_empty());

    p.a.repo_git(&["rm", "--quiet", "--cached", "skills/gmail/.env"]);

    assert_eq!(pending(&p.a), moves(&[("gmail", Change::Updated)]));
    assert_eq!(run(&p.a).sent, moves(&[("gmail", Change::Updated)]));
    assert_eq!(sent_files(&p.remote), ["skills/gmail/SKILL.md"]);
    assert_eq!(text(&env), Some("KEY=2".to_owned()));
    assert!(pending(&p.a).is_empty());
}
