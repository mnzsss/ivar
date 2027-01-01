#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use camino::Utf8Path;

use super::*;
use crate::action::global::fixture::{
    Machine, Pair, commit_to, external, moves, pair, paste, run, separates_case, skill_text,
};
use crate::action::global::sync::sync;
use crate::action::global::{Change, conflict::UNTOUCHED};
use crate::store::global as store;

const FILE: &str = "100644";
const IGNORED: &str = "skill.global.ignored_file";

/// Write a file of the copy of this machine, making its folders.
pub(super) fn put(machine: &Machine, path: &str, text: &str) {
    let path = machine.layout().repo().join(path);
    fs::ensure_dir(path.parent().unwrap()).unwrap();
    fs::write_text(&path, text).unwrap();
}

pub(super) fn text(machine: &Machine, path: &str) -> Option<String> {
    fs::read_text(&machine.layout().repo().join(path)).unwrap()
}

/// What the repository has, asked of the repository itself.
pub(super) fn sent(remote: &Utf8Path) -> Vec<String> {
    let out = std::process::Command::new("git")
        .args([
            "-C",
            remote.as_str(),
            "ls-tree",
            "-r",
            "-z",
            "--name-only",
            "main",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout)
        .unwrap()
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect()
}

fn holds(remote: &Utf8Path, part: &str) -> bool {
    sent(remote).iter().any(|path| path.contains(part))
}

pub(super) fn refusal(machine: &Machine) -> Failure {
    sync(&machine.ctx).unwrap_err()
}

/// Both machines have `gmail`, which ignores `rules`.
fn shared_gmail(rules: &str) -> Pair {
    let p = pair();
    p.a.write("gmail", "one");
    put(&p.a, "skills/gmail/.gitignore", rules);
    run(&p.a);
    run(&p.b);
    p
}

/// The private files of the second machine.
fn private(machine: &Machine) {
    put(machine, "skills/gmail/token.json", "secret");
    put(machine, "skills/gmail/cache/page", "cached");
}

fn assert_kept(p: &Pair) {
    assert!(!holds(&p.remote, "token.json"), "{:?}", sent(&p.remote));
    assert!(!holds(&p.remote, "cache/"), "{:?}", sent(&p.remote));
    assert_eq!(
        text(&p.b, "skills/gmail/token.json").as_deref(),
        Some("secret")
    );
    assert_eq!(
        text(&p.b, "skills/gmail/cache/page").as_deref(),
        Some("cached")
    );
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Arrives {
    Removal,
    Rename,
    Pointer,
    OtherRule,
}

fn change(machine: &Machine, arrives: Arrives) {
    let gmail = machine.layout().skill("gmail");
    match arrives {
        Arrives::Removal => fs::remove_path(&gmail).unwrap(),
        Arrives::Rename => fs::rename(&gmail, &machine.layout().skill("mail")).unwrap(),
        Arrives::Pointer => {
            fs::remove_path(&gmail).unwrap();
            let pointer = store::pointer("gmail", &external()).unwrap();
            put(machine, "skills/gmail/SKILL.md", &pointer);
        }
        Arrives::OtherRule => put(machine, "skills/gmail/.gitignore", "other\n"),
    }
}

#[test]
fn a_change_that_arrives_sends_no_file_git_ignored_here() {
    use Arrives::{OtherRule, Pointer, Removal, Rename};
    for arrives in [Removal, Rename, Pointer, OtherRule] {
        for unsent in [false, true] {
            let p = shared_gmail("token.json\ncache/\n");
            private(&p.b);
            if unsent {
                p.b.write("fresh", "one");
            }
            change(&p.a, arrives);
            run(&p.a);

            run(&p.b);
            p.b.write("audit", "one");
            run(&p.b);

            assert!(holds(&p.remote, "skills/audit/"), "{arrives:?} {unsent}");
            assert_kept(&p);
        }
    }
}

const REINCLUDED: &str = "skill.global.reincluded_file";

#[test]
fn a_negation_that_arrives_sends_no_file_git_ignored_here() {
    for rules in [
        "token.json\ncache/\n!*.json\n",
        "!*.json\n",
        "*\n!*/\n!*.md\n!*.json\n!.gitignore\n",
    ] {
        let p = shared_gmail("token.json\ncache/\n");
        private(&p.b);
        put(&p.a, "skills/gmail/.gitignore", rules);
        run(&p.a);
        let head = p.b.head();

        let failure = refusal(&p.b);

        assert_eq!(failure.code, REINCLUDED, "{rules}");
        assert!(
            failure.what.contains("`skills/gmail/token.json`"),
            "{}",
            failure.what
        );
        assert_eq!(failure.actual.as_deref(), Some(UNTOUCHED));
        assert_eq!(p.b.head(), head, "{rules}");
        assert!(!holds(&p.remote, "token.json"), "{rules}");
    }
}

#[test]
fn a_negation_that_names_an_ignored_folder_sends_nothing_in_it() {
    for rules in ["!cache/\n", "!cache\n", "cache/\n!cache/\n", "*\n!cache/\n"] {
        let p = shared_gmail("cache/\n");
        put(&p.b, "skills/gmail/cache/page", "secret");
        put(&p.a, "skills/gmail/.gitignore", rules);
        run(&p.a);
        let head = p.b.head();

        let failure = refusal(&p.b);

        assert_eq!(failure.code, REINCLUDED, "{rules}");
        assert!(
            failure.what.contains("`skills/gmail/cache/`"),
            "{}",
            failure.what
        );
        assert_eq!(p.b.head(), head, "{rules}");
        assert!(!holds(&p.remote, "cache/"), "{rules}");
    }
}

#[test]
fn a_later_negation_does_not_send_a_file_ivar_went_on_ignoring() {
    let p = shared_gmail("token.json\n");
    put(&p.b, "skills/gmail/token.json", "secret");
    put(&p.a, "skills/gmail/.gitignore", "other\n");
    run(&p.a);
    run(&p.b);
    put(&p.a, "skills/gmail/.gitignore", "!*.json\n");
    run(&p.a);

    assert_eq!(refusal(&p.b).code, REINCLUDED);

    fs::remove_path(&p.b.layout().skill("gmail/token.json")).unwrap();
    run(&p.b);
    assert!(!holds(&p.remote, "token.json"));
}

#[test]
fn a_negation_does_not_stop_a_sync_over_what_a_program_left() {
    let p = shared_gmail("other\n");
    put(&p.b, "skills/gmail/.DS_Store", "mine");
    put(&p.a, "skills/gmail/.gitignore", "!*\n");
    run(&p.a);

    run(&p.b);
}

#[test]
fn a_rule_that_no_commit_carries_adds_no_line_to_the_exclude_list() {
    let p = shared_gmail("other\n");
    put(&p.b, "skills/gmail/.venv/.gitignore", "*\n");
    put(&p.b, "skills/gmail/.venv/lib/a.py", "a");
    let exclude = p.b.layout().repo().join(".git/info/exclude");
    let before = fs::read_text(&exclude).unwrap();
    p.a.write("audit", "one");
    run(&p.a);

    run(&p.b);

    assert_eq!(fs::read_text(&exclude).unwrap(), before);
    assert!(!holds(&p.remote, ".venv"));
}

#[test]
fn a_local_rule_is_not_written_through_a_link_that_arrives() {
    let p = shared_gmail("token.json\n");
    put(&p.b, "skills/gmail/token.json", "secret");
    // Beside the skills nothing is sent, and git does not ignore this file.
    put(&p.b, "tools/env/.gitignore", "cache/\n");
    let elsewhere = p.b.home.join("elsewhere");
    fs::ensure_dir(&elsewhere).unwrap();
    commit_to(
        &p.remote,
        &[
            (FILE, "skills/gmail/SKILL.md", &skill_text("gmail", "one")),
            (FILE, "skills/gmail/.gitignore", "token.json\n"),
            ("120000", "tools/env", elsewhere.as_str()),
        ],
    );

    assert_eq!(refusal(&p.b).code, "skill.global.unsent_file");

    assert!(!fs::exists(&elsewhere.join(".gitignore")).unwrap());
}

#[test]
fn choosing_a_side_sends_no_file_git_ignored_here() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum First {
        Removes,
        DropsTheLine,
        HasItsOwn,
    }
    for first in [First::Removes, First::DropsTheLine, First::HasItsOwn] {
        for picks in [1, 2] {
            let p = pair();
            if first != First::HasItsOwn {
                p.a.write("gmail", "one");
                put(&p.a, "skills/gmail/.gitignore", "token.json\ncache/\n");
                run(&p.a);
                run(&p.b);
                p.b.write("gmail", "here");
            } else {
                p.b.write("gmail", "here");
                put(&p.b, "skills/gmail/.gitignore", "token.json\ncache/\n");
            }
            private(&p.b);
            match first {
                First::Removes => fs::remove_path(&p.a.layout().skill("gmail")).unwrap(),
                First::DropsTheLine => {
                    p.a.write("gmail", "there");
                    put(&p.a, "skills/gmail/.gitignore", "other\n");
                }
                First::HasItsOwn => p.a.write("gmail", "there"),
            }
            run(&p.a);
            let theirs = p.a.keeps("gmail");
            let ours = p.b.keeps("gmail");

            let failure = refusal(&p.b);

            assert_eq!(failure.code, "skill.global.conflict", "{first:?}");
            for action in failure.fix_actions.iter().take(picks) {
                paste(action.command.as_deref().unwrap());
                run(&p.b);
            }
            run(&p.a);
            assert_kept(&p);
            let chosen = if picks == 2 { ours } else { theirs };
            assert_eq!(p.a.keeps("gmail"), chosen, "{first:?} {picks}");
            assert_eq!(p.b.keeps("gmail"), chosen, "{first:?} {picks}");
        }
    }
}

#[test]
fn a_file_this_machine_ignores_is_not_replaced() {
    for (mine, rule, arrives, same_name) in [
        ("data.json", "data.json", "data.json", false),
        ("data", "data", "data/x", false),
        ("cache/x", "cache/", "cache", false),
        ("keys/a.key", "*.key", "keys", false),
        ("Token.json", "Token.json", "token.json", true),
        ("Cache/x", "Cache/", "cache/x", true),
    ] {
        let p = shared_gmail("other\n");
        put(&p.b, "skills/gmail/.gitignore", &format!("other\n{rule}\n"));
        run(&p.b);
        run(&p.a);
        let (mine, arrives) = (
            format!("skills/gmail/{mine}"),
            format!("skills/gmail/{arrives}"),
        );
        put(&p.b, &mine, "mine");
        put(&p.a, "skills/gmail/.gitignore", "other\n");
        put(&p.a, &arrives, "theirs");
        run(&p.a);
        let head = p.b.head();

        if same_name && separates_case(&p.b.layout().repo()) {
            run(&p.b);
            assert_eq!(text(&p.b, &mine).as_deref(), Some("mine"), "{mine}");
            assert_eq!(text(&p.b, &arrives).as_deref(), Some("theirs"), "{mine}");
            continue;
        }
        let failure = refusal(&p.b);

        assert_eq!(failure.code, IGNORED, "{mine}");
        assert_eq!(
            failure.what,
            format!("the repository now has files that git ignores on this machine: `{arrives}`")
        );
        assert_eq!(failure.actual.as_deref(), Some(UNTOUCHED));
        assert_eq!(
            failure.fix_actions[0].what,
            format!(
                "In `{}`, move each one somewhere else to keep it, or delete it. Then sync again.",
                p.b.layout().repo()
            )
        );
        assert_eq!(text(&p.b, &mine).as_deref(), Some("mine"), "{mine}");
        assert_eq!(p.b.head(), head, "{mine}");
        let first = mine.split('/').nth(2).unwrap();
        fs::remove_path(&p.b.layout().skill("gmail").join(first)).unwrap();
        run(&p.b);
        assert_eq!(text(&p.b, &arrives).as_deref(), Some("theirs"), "{mine}");
    }
}

#[test]
fn a_conflict_waits_until_the_ignored_file_is_out_of_the_way() {
    let p = shared_gmail("token.json\n");
    private(&p.b);
    p.a.write("gmail", "there");
    put(&p.a, "skills/gmail/.gitignore", "other\n");
    put(&p.a, "skills/gmail/token.json", "theirs");
    run(&p.a);
    p.b.write("gmail", "here");

    assert_eq!(refusal(&p.b).code, IGNORED);

    fs::remove_path(&p.b.layout().skill("gmail/token.json")).unwrap();
    assert_eq!(refusal(&p.b).code, "skill.global.conflict");
}

#[test]
fn an_ignored_file_with_the_content_that_arrives_stops_nothing() {
    let p = shared_gmail("token.json\n");
    put(&p.b, "skills/gmail/token.json", "same");
    put(&p.a, "skills/gmail/.gitignore", "other\n");
    put(&p.a, "skills/gmail/token.json", "same");
    run(&p.a);
    run(&p.b);

    put(&p.b, "skills/gmail/token.json", "changed");
    let result = run(&p.b);

    assert_eq!(result.sent, moves(&[("gmail", Change::Updated)]));
    run(&p.a);
    assert_eq!(
        text(&p.a, "skills/gmail/token.json").as_deref(),
        Some("changed")
    );
}

#[test]
fn an_ignored_link_is_not_replaced() {
    let p = shared_gmail("token.json\n");
    let elsewhere = p.b.home.join("token");
    fs::write_text(&elsewhere, "same").unwrap();
    let link = p.b.layout().skill("gmail/token.json");
    fs::create_symlink(&elsewhere, &link).unwrap();
    put(&p.a, "skills/gmail/.gitignore", "other\n");
    put(&p.a, "skills/gmail/token.json", "same");
    run(&p.a);

    assert_eq!(refusal(&p.b).code, IGNORED);

    assert_eq!(
        fs::read_symlink(&link).unwrap(),
        fs::SymlinkTarget::Target(elsewhere)
    );
}

/// Both machines have `gmail`, and the second ignores its `data`.
fn gmail_ignoring_data() -> Pair {
    let p = shared_gmail("other\n");
    let exclude = p.b.layout().repo().join(".git/info/exclude");
    let known = fs::read_text(&exclude).unwrap().unwrap_or_default();
    fs::write_text(&exclude, &format!("{known}skills/gmail/data\n")).unwrap();
    p
}

/// The second machine, where `data` of `gmail` links to `target`, refuses what
/// the first one has under `data`, and names the link once.
fn assert_link_refused(p: &Pair, target: &Utf8Path, arrives: &[&str]) {
    let link = p.b.layout().skill("gmail/data");
    fs::create_symlink(target, &link).unwrap();
    for name in arrives {
        put(&p.a, &format!("skills/gmail/data/{name}"), "same");
    }
    run(&p.a);
    let head = p.b.head();

    let failure = refusal(&p.b);

    assert_eq!(failure.code, IGNORED);
    assert_eq!(
        failure.what,
        "the repository now has files that git ignores on this machine: `skills/gmail/data`"
    );
    assert_eq!(failure.actual.as_deref(), Some(UNTOUCHED));
    assert_eq!(p.b.head(), head);
    assert_eq!(
        fs::read_symlink(&link).unwrap(),
        fs::SymlinkTarget::Target(target.to_owned())
    );
}

#[test]
fn an_ignored_link_to_a_folder_is_not_replaced_by_a_folder() {
    let p = gmail_ignoring_data();
    let elsewhere = p.b.home.join("data");
    fs::ensure_dir(&elsewhere).unwrap();

    assert_link_refused(&p, &elsewhere, &["x.md", "y.md"]);

    assert!(!fs::exists(&elsewhere.join("x.md")).unwrap());
}

#[test]
fn an_ignored_link_is_not_replaced_when_its_target_has_what_arrives() {
    let p = gmail_ignoring_data();
    let elsewhere = p.b.home.join("data");
    fs::ensure_dir(&elsewhere).unwrap();
    fs::write_text(&elsewhere.join("x.md"), "same").unwrap();

    assert_link_refused(&p, &elsewhere, &["x.md"]);
}

#[test]
fn an_ignored_link_to_a_file_is_not_replaced_by_a_folder() {
    let p = gmail_ignoring_data();
    let elsewhere = p.b.home.join("data");
    fs::write_text(&elsewhere, "mine").unwrap();

    assert_link_refused(&p, &elsewhere, &["x.md"]);

    assert_eq!(fs::read_text(&elsewhere).unwrap().as_deref(), Some("mine"));
}

#[test]
fn an_ignored_link_is_not_replaced_for_what_a_program_left() {
    let p = gmail_ignoring_data();
    let elsewhere = p.b.home.join("data");
    fs::ensure_dir(&elsewhere).unwrap();
    // The first machine sends it only when told to.
    put(&p.a, "skills/gmail/data/.DS_Store", "theirs");
    p.a.repo_git(&["add", "-f", "skills/gmail/data/.DS_Store"]);
    p.a.repo_git(&["commit", "-qm", "x"]);

    assert_link_refused(&p, &elsewhere, &[]);
}

#[test]
fn an_ignored_folder_takes_a_file_it_does_not_have() {
    let p = gmail_ignoring_data();
    put(&p.b, "skills/gmail/data/y.md", "mine");
    put(&p.a, "skills/gmail/data/x.md", "theirs");
    run(&p.a);

    run(&p.b);

    assert_eq!(
        text(&p.b, "skills/gmail/data/x.md").as_deref(),
        Some("theirs")
    );
    assert_eq!(
        text(&p.b, "skills/gmail/data/y.md").as_deref(),
        Some("mine")
    );
}

#[test]
fn an_ignored_file_beside_the_skills_is_not_replaced() {
    let p = pair();
    commit_to(&p.remote, &[(FILE, ".gitignore", "todo.txt\n")]);
    run(&p.b);
    put(&p.b, "todo.txt", "mine");
    commit_to(&p.remote, &[(FILE, "todo.txt", "theirs")]);

    let failure = refusal(&p.b);

    assert_eq!(failure.code, IGNORED);
    assert!(failure.what.ends_with("`todo.txt`"), "{}", failure.what);
    assert_eq!(text(&p.b, "todo.txt").as_deref(), Some("mine"));
}

#[test]
fn a_long_list_of_ignored_files_is_cut() {
    let p = shared_gmail("*.key\n");
    put(&p.a, "skills/gmail/.gitignore", "other\n");
    for number in 10..22 {
        let path = format!("skills/gmail/{number}.key");
        put(&p.b, &path, "mine");
        put(&p.a, &path, "theirs");
    }
    run(&p.a);

    let what = refusal(&p.b).what;

    assert!(what.contains("`skills/gmail/10.key`, "), "{what}");
    assert!(what.ends_with("`skills/gmail/19.key` and 2 more"), "{what}");
}

#[test]
fn the_folder_of_a_skill_that_left_stays_with_what_git_ignored() {
    let p = shared_gmail("token.json\n");
    put(&p.b, "skills/gmail/token.json", "secret");
    fs::remove_path(&p.a.layout().skill("gmail")).unwrap();
    run(&p.a);

    let result = sync(&p.b.ctx).unwrap();

    assert_eq!(result.value.received, moves(&[("gmail", Change::Removed)]));
    assert_eq!(
        text(&p.b, "skills/gmail/token.json").as_deref(),
        Some("secret")
    );
    assert_eq!(result.warnings.len(), 1, "{:?}", result.warnings);
    let warning = &result.warnings[0];
    assert_eq!(warning.code, "skill.unreadable");
    assert!(warning.what.contains("ivar skill remove -g gmail"));
    assert!(
        warning.what.contains("delete the skill and its folder"),
        "{}",
        warning.what
    );
}

#[test]
fn a_folder_that_only_holds_ignored_files_is_not_ignored() {
    let p = shared_gmail("*.key\n");
    put(&p.b, "skills/gmail/keys/a.key", "secret");
    p.a.write("gmail", "two");
    put(&p.a, "skills/gmail/.gitignore", "other\n");
    run(&p.a);
    run(&p.b);

    put(&p.b, "skills/gmail/keys/readme.md", "read me");
    run(&p.b);

    assert!(holds(&p.remote, "keys/readme.md"));
    assert!(!holds(&p.remote, "a.key"));
}

#[test]
fn a_name_that_is_a_pattern_is_ignored_as_it_is() {
    let names = [
        "a b.key",
        "[x]*?.key",
        "#h.key",
        "!n.key",
        "back\\s.key",
        "end .key",
        "two\nlines.key",
    ];
    let p = shared_gmail("*.key\n");
    for name in names {
        put(&p.b, &format!("skills/gmail/{name}"), "secret");
    }
    put(&p.a, "skills/gmail/.gitignore", "other\n");
    put(&p.a, "skills/gmail/shared.key", "shared");
    run(&p.a);

    run(&p.b);
    p.b.write("audit", "one");
    run(&p.b);

    let keys = sent(&p.remote)
        .into_iter()
        .filter(|path| path.ends_with(".key"))
        .collect::<Vec<_>>();
    assert_eq!(keys, ["skills/gmail/shared.key"]);
}

#[test]
fn what_a_program_left_does_not_stop_a_sync() {
    let p = shared_gmail("other\n");
    put(&p.a, "skills/gmail/.DS_Store", "theirs");
    p.a.repo_git(&["add", "-f", "skills/gmail/.DS_Store"]);
    p.a.repo_git(&["commit", "-qm", "x"]);
    run(&p.a);
    put(&p.b, "skills/gmail/.DS_Store", "mine");

    run(&p.b);

    assert_eq!(
        text(&p.b, "skills/gmail/.DS_Store").as_deref(),
        Some("theirs")
    );
}

#[test]
fn a_file_this_machine_stops_ignoring_is_sent() {
    let p = shared_gmail("token.json\n");
    put(&p.b, "skills/gmail/token.json", "public now");
    run(&p.b);
    assert!(!holds(&p.remote, "token.json"));

    put(&p.b, "skills/gmail/.gitignore", "other\n");
    run(&p.b);

    assert!(holds(&p.remote, "token.json"));
}
