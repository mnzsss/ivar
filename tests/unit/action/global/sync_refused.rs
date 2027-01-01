//! Syncs that cannot simply finish: each one does, or says how.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use camino::Utf8PathBuf;

use super::*;
use crate::action::global::fixture::{Hook, Machine, Pair, moves, pair, paste, run, skill_text};
use crate::action::skill::toggle::ToggleInput;
use crate::infra::fs;
use crate::test_support::write_executable;

/// fish is not at hand in the tests, so this holds the command to what it reads
/// as `sh` does: no `\` inside single quotes, and outside them only `\'` and `\\`.
#[test]
fn the_way_out_is_one_script_for_sh_in_any_shell() {
    for empty in [false, true] {
        let path = Utf8Path::new("/tmp/a b'c\\d");

        let failure = push_refused(path, empty, String::new());

        let command = failure.fix_actions[0].command.as_deref().unwrap();
        let words = shlex::split(command).unwrap();
        assert_eq!(words.len(), 3, "{command}");
        assert_eq!(words[..2], ["sh", "-c"], "{command}");
        let start = if empty { "if base=$(" } else { "base=$(" };
        assert!(words[2].starts_with(start), "{command}");
        assert!(words[2].contains(&word(path.as_str())), "{command}");

        let mut chars = command.strip_prefix("sh -c ").unwrap().chars();
        let mut quoted = false;
        while let Some(c) = chars.next() {
            match c {
                '\'' => quoted = !quoted,
                '\\' => {
                    assert!(!quoted, "{command}");
                    assert!(matches!(chars.next(), Some('\'' | '\\')), "{command}");
                }
                _ => assert!(quoted, "{command}"),
            }
        }
        assert!(!quoted, "{command}");
    }
}

/// `mail` is on both machines; then `a` removes it, or renames it to `gmail`,
/// and `b` adds a file to it.
fn parted(rename: bool) -> Pair {
    let p = pair();
    p.a.write("mail", "one");
    run(&p.a);
    run(&p.b);
    let mail = p.a.layout().skill("mail");
    if rename {
        fs::rename(&mail, &p.a.layout().skill("gmail")).unwrap();
    } else {
        fs::remove_path(&mail).unwrap();
    }
    fs::write_text(&p.b.layout().skill("mail/rules.md"), "rules").unwrap();
    p
}

#[test]
fn a_skill_removed_on_one_side_and_added_to_on_the_other_waits_for_the_person() {
    for rename in [false, true] {
        for remover_first in [false, true] {
            for picks in [1, 2] {
                let case = format!("{rename} {remover_first} {picks}");
                let p = parted(rename);
                let (first, last) = if remover_first {
                    (&p.a, &p.b)
                } else {
                    (&p.b, &p.a)
                };
                run(first);
                let before = last.keeps("mail");

                let failure = sync(&last.ctx).unwrap_err();

                assert_eq!(failure.code, "skill.global.conflict", "{case}");
                assert_eq!(
                    failure.what, "changed on this machine and in the repository: mail",
                    "{case}"
                );
                assert_eq!(last.keeps("mail"), before, "{case}");
                for action in failure.fix_actions.iter().take(picks) {
                    paste(action.command.as_deref().unwrap());
                    run(last);
                }
                run(first);
                let kept = (picks == 2) == remover_first;
                for machine in [first, last] {
                    let rules = machine.layout().skill("mail/rules.md");
                    assert_eq!(
                        machine.keeps("mail"),
                        kept.then(|| skill_text("mail", "one")),
                        "{case}"
                    );
                    assert_eq!(fs::exists(&rules).unwrap(), kept, "{case}");
                }
            }
        }
    }
}

/// Refuses a push in which some new commit has `FORBIDDEN` in a file.
const REFUSE: &str = r#"#!/bin/sh
while read old new ref; do
  case "$old" in *[!0]*) range="$old..$new" ;; *) range="$new" ;; esac
  for commit in $(git rev-list "$range"); do
    if git grep -q FORBIDDEN "$commit"; then echo 'that word is not allowed' >&2; exit 1; fi
  done
done
"#;

/// The failure says that syncing again is enough, with no command to paste.
fn assert_sync_again(failure: &Failure, case: &str) {
    assert_eq!(failure.code, "skill.global.push_refused", "{case}");
    assert_eq!(failure.fix_actions.len(), 1, "{case}");
    let action = &failure.fix_actions[0];
    assert_eq!(action.code, "skill.global.sync_again", "{case}");
    assert_eq!(
        action.command.as_deref(),
        Some("ivar skill sync -g"),
        "{case}"
    );
}

/// The commits of the repository that add or take away `text`.
fn sent_with(remote: &Utf8Path, text: &str) -> String {
    let found = std::process::Command::new("git")
        .args(["-C", remote.as_str(), "log", "--all", "--oneline"])
        .arg(format!("-S{text}"))
        .output()
        .unwrap();
    assert!(found.status.success());
    String::from_utf8(found.stdout).unwrap()
}

/// Commit by hand all that is in `skills/`.
fn by_hand(machine: &Machine) {
    machine.repo_git(&["add", "-A", "skills"]);
    machine.repo_git(&["commit", "-qm", "by hand"]);
}

#[test]
fn what_the_repository_refuses_can_be_taken_out() {
    for sent_before in [false, true] {
        let case = format!("{sent_before}");
        let p = pair();
        if sent_before {
            p.a.write("base", "one");
            run(&p.a);
        }
        write_executable(&p.remote.join("hooks/pre-receive"), REFUSE);
        p.a.write("notes", "one");
        let secret = p.a.layout().skill("notes/big.md");
        fs::write_text(&secret, "FORBIDDEN").unwrap();

        let failure = sync(&p.a.ctx).unwrap_err();

        assert_sync_again(&failure, &case);
        let actual = failure.actual.as_deref().unwrap();
        assert!(actual.contains("that word is not allowed"), "{actual}");
        fs::remove_path(&secret).unwrap();
        p.a.write("audit", "one");

        assert_eq!(
            run(&p.a).sent,
            moves(&[("audit", Change::Added), ("notes", Change::Added)]),
            "{case}"
        );
        assert_eq!(sent_with(&p.remote, "FORBIDDEN"), "", "{case}");
        run(&p.b);
        assert!(p.b.reads("notes").is_some() && p.b.reads("audit").is_some());
    }
}

#[test]
fn nothing_written_while_the_branch_was_protected_is_sent_once_deleted() {
    let p = pair();
    p.a.write("base", "one");
    run(&p.a);
    let hook = p.remote.join("hooks/pre-receive");
    write_executable(&hook, "#!/bin/sh\nexit 1\n");
    p.a.write("notes", "one");
    let secret = p.a.layout().skill("notes/big.md");
    fs::write_text(&secret, "PRIVATE-TEXT").unwrap();

    let failure = sync(&p.a.ctx).unwrap_err();

    assert_sync_again(&failure, "protected");
    fs::remove_path(&secret).unwrap();
    fs::remove_path(&hook).unwrap();
    assert_eq!(run(&p.a).sent, moves(&[("notes", Change::Added)]));
    assert_eq!(sent_with(&p.remote, "PRIVATE-TEXT"), "");
}

/// What is done about the refused file before syncing again, with nothing else
/// pending.
#[derive(Debug, Clone, Copy)]
enum TakenOut {
    NewFile,
    NewSkill,
    Edit,
}

#[test]
fn the_way_out_works_when_taking_it_out_is_all_that_changed() {
    for sent_before in [false, true] {
        for taken in [TakenOut::NewFile, TakenOut::NewSkill, TakenOut::Edit] {
            let case = format!("{sent_before} {taken:?}");
            let p = pair();
            if sent_before {
                p.a.write("base", "one");
                run(&p.a);
            }
            write_executable(&p.remote.join("hooks/pre-receive"), REFUSE);
            // On an empty repository this is all there is to send.
            if !sent_before && !matches!(taken, TakenOut::NewSkill) {
                p.a.write("base", "one");
            }
            let secret = p.a.layout().skill("base/secret.md");
            match taken {
                TakenOut::NewFile => fs::write_text(&secret, "FORBIDDEN").unwrap(),
                TakenOut::NewSkill => p.a.write("notes", "FORBIDDEN"),
                TakenOut::Edit => p.a.write("base", "FORBIDDEN"),
            }
            let failure = sync(&p.a.ctx).unwrap_err();
            assert_sync_again(&failure, &case);
            match taken {
                TakenOut::NewFile => fs::remove_path(&secret).unwrap(),
                TakenOut::NewSkill => fs::remove_path(&p.a.layout().skill("notes")).unwrap(),
                TakenOut::Edit => p.a.write("base", "one"),
            }

            run(&p.a);

            assert_eq!(sent_with(&p.remote, "FORBIDDEN"), "", "{case}");
            // A name that was taken out is free for another machine to use.
            p.b.write("notes", "two");
            run(&p.b);
            run(&p.a);
            assert_eq!(
                p.a.keeps("notes"),
                Some(skill_text("notes", "two")),
                "{case}"
            );
        }
    }
}

/// The file of `base` that is taken out of git: one a rule names, and a `.env`,
/// which needs none.
const PRIVATE: [&str; 2] = ["config.json", ".env"];

/// The first machine sent `base/<file>`, the repository then refused another
/// skill, committed by hand, and the person took the file out of git, put a token in it and
/// corrected that skill. `synced` runs one more refused sync before the way
/// out. Returns the command of the last refusal.
fn taken_out(file: &str, synced: bool) -> (Pair, String) {
    let p = pair();
    p.a.write("base", "one");
    let private = p.a.layout().skill("base").join(file);
    fs::write_text(&private, "one").unwrap();
    // A `.env` only reaches git by hand.
    p.a.repo_git(&["add", "-f", &format!("skills/base/{file}")]);
    p.a.repo_git(&["commit", "-qm", "by hand"]);
    run(&p.a);
    write_executable(&p.remote.join("hooks/pre-receive"), REFUSE);
    p.a.write("notes", "FORBIDDEN");
    by_hand(&p.a);
    let mut failure = sync(&p.a.ctx).unwrap_err();
    if file != ".env" {
        fs::write_text(&p.a.layout().skill("base/.gitignore"), "config.json\n").unwrap();
    }
    p.a.repo_git(&["rm", "--quiet", "--cached", &format!("skills/base/{file}")]);
    fs::write_text(&private, "TOKEN").unwrap();
    p.a.write("notes", "one");
    if synced {
        // Refused for the commit that was not sent, which still has the word.
        failure = sync(&p.a.ctx).unwrap_err();
    }
    assert_eq!(failure.code, "skill.global.push_refused", "{file} {synced}");
    let command = failure.fix_actions.first().unwrap().command.clone();
    (p, command.unwrap())
}

/// The token stayed here, and the other machine has the corrected skill.
fn assert_stayed_out(p: &Pair, file: &str, case: &str) {
    run(&p.b);
    let private = p.a.layout().skill("base").join(file);
    let kept = fs::read_text(&private).unwrap();
    assert_eq!(kept.as_deref(), Some("TOKEN"), "{case}");
    let other = p.b.layout().skill("base").join(file);
    assert!(!fs::exists(&other).unwrap(), "{case}");
    assert_eq!(
        p.b.keeps("notes"),
        Some(skill_text("notes", "one")),
        "{case}"
    );
    assert_eq!(sent_with(&p.remote, "TOKEN"), "", "{case}");
}

#[test]
fn the_way_out_leaves_out_of_git_what_was_taken_out_of_it() {
    for file in PRIVATE {
        for synced in [false, true] {
            let (p, command) = taken_out(file, synced);

            paste(&command);
            run(&p.a);

            assert_stayed_out(&p, file, &format!("{file} {synced}"));
        }
    }
}

/// Paste `command` with a `git` that fails from its call number `from` on.
/// Returns whether the command still ran to the end.
fn paste_cut(command: &str, from: usize) -> bool {
    let (_guard, bin) = crate::test_support::canonical_temp_dir();
    let found = std::process::Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap();
    let real = String::from_utf8(found.stdout).unwrap();
    let real = real.trim();
    let count = bin.join("count");
    write_executable(
        &bin.join("git"),
        &format!(
            "#!/bin/sh\necho >> '{count}'\n[ \"$(wc -l < '{count}')\" -ge {from} ] && exit 1\nexec '{real}' \"$@\"\n"
        ),
    );
    std::process::Command::new("sh")
        .args(["-c", &format!("PATH='{bin}':\"$PATH\"\n{command}")])
        .output()
        .unwrap()
        .status
        .success()
}

#[test]
fn a_way_out_that_was_cut_short_sends_nothing_taken_out_of_git() {
    for file in PRIVATE {
        for again in [false, true] {
            for from in 1.. {
                let case = format!("{file} {again} {from}");
                let (p, command) = taken_out(file, false);

                let ended = paste_cut(&command, from);

                if again {
                    paste(&command);
                    run(&p.a);
                } else if let Err(failure) = sync(&p.a.ctx) {
                    assert_eq!(failure.code, "skill.global.push_refused", "{case}");
                    assert!(!ended, "refused after the whole command: {case}");
                    continue;
                }
                assert_stayed_out(&p, file, &case);
                if ended {
                    break;
                }
                assert!(from < 20, "{case}");
            }
        }
    }
}

/// What the refused commits did to the names of `base`.
#[derive(Debug, Clone, Copy)]
enum Names {
    FolderBecameLink,
    FolderDeleted,
    CaseOnly,
}

#[test]
fn the_way_out_keeps_what_the_refused_commits_did_to_the_names() {
    for names in [
        Names::FolderBecameLink,
        Names::FolderDeleted,
        Names::CaseOnly,
    ] {
        let case = format!("{names:?}");
        let p = pair();
        p.a.write("base", "one");
        let base = p.a.layout().skill("base");
        fs::ensure_dir(&base.join("docs")).unwrap();
        fs::ensure_dir(&base.join("reference")).unwrap();
        fs::write_text(&base.join("docs/a.md"), "a").unwrap();
        fs::write_text(&base.join("reference/b.md"), "b").unwrap();
        fs::write_text(&base.join("Notes.md"), "notes").unwrap();
        run(&p.a);
        run(&p.b);
        write_executable(&p.remote.join("hooks/pre-receive"), "#!/bin/sh\nexit 1\n");
        match names {
            Names::FolderBecameLink => {
                fs::remove_path(&base.join("docs")).unwrap();
                fs::create_symlink("reference".into(), &base.join("docs")).unwrap();
            }
            Names::FolderDeleted => fs::remove_path(&base.join("docs")).unwrap(),
            Names::CaseOnly => {
                p.a.repo_git(&["mv", "skills/base/Notes.md", "skills/base/notes.md"]);
            }
        }
        by_hand(&p.a);
        let failure = sync(&p.a.ctx).unwrap_err();
        assert_eq!(failure.code, "skill.global.push_refused", "{case}");
        fs::remove_path(&p.remote.join("hooks/pre-receive")).unwrap();

        paste(failure.fix_actions[0].command.as_deref().unwrap());
        run(&p.a);
        run(&p.b);

        let (docs, notes): (&[&str], &str) = match names {
            Names::FolderBecameLink => (&["docs"], "Notes.md"),
            Names::FolderDeleted => (&[], "Notes.md"),
            Names::CaseOnly => (&["docs/a.md"], "notes.md"),
        };
        let mut expected = [notes, "SKILL.md", "reference/b.md"]
            .iter()
            .chain(docs)
            .map(|file| Utf8PathBuf::from("skills/base").join(file))
            .collect::<Vec<_>>();
        expected.sort();
        for machine in [&p.a, &p.b] {
            let repo = machine.layout().repo();
            let mut files = linked::files(&repo, "HEAD").unwrap();
            files.sort();
            assert_eq!(files, expected, "{case}");
        }
        let repository = linked::files(&p.a.layout().repo(), linked::REMOTE_HEAD).unwrap();
        assert_eq!(repository.len(), expected.len(), "{case}");
    }
}

/// What the first machine does between a refusal and pasting its command,
/// while the second one goes on sending.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Since {
    Fetched,
    Synced,
    SyncedThenRemoved,
    SyncedThenChanged,
}

#[test]
fn the_way_out_keeps_what_arrived_since_the_refusal() {
    for sent_before in [false, true] {
        for since in [
            Since::Fetched,
            Since::Synced,
            Since::SyncedThenRemoved,
            Since::SyncedThenChanged,
        ] {
            let case = format!("{sent_before} {since:?}");
            let p = pair();
            if sent_before {
                p.a.write("base", "one");
                run(&p.a);
            }
            write_executable(&p.remote.join("hooks/pre-receive"), REFUSE);
            p.a.write("notes", "one");
            let secret = p.a.layout().skill("notes/big.md");
            fs::write_text(&secret, "FORBIDDEN").unwrap();
            by_hand(&p.a);
            let refusal = sync(&p.a.ctx).unwrap_err();
            let command = refusal.fix_actions.first().unwrap().command.as_deref();
            fs::remove_path(&secret).unwrap();
            p.b.write("other", "one");
            run(&p.b);

            if since == Since::Fetched {
                linked::fetch(&p.a.layout().repo()).unwrap();
            } else {
                let again = sync(&p.a.ctx).unwrap_err();
                assert_eq!(again.code, "skill.global.push_refused", "{case}");
                assert!(p.a.keeps("other").is_some(), "{case}");
            }
            if since == Since::SyncedThenRemoved {
                fs::remove_path(&p.b.layout().skill("other")).unwrap();
                run(&p.b);
            }
            if since == Since::SyncedThenChanged {
                p.b.write("other", "two");
                run(&p.b);
            }
            paste(command.unwrap());
            run(&p.a);
            run(&p.b);

            let other = match since {
                Since::SyncedThenRemoved => None,
                Since::SyncedThenChanged => Some(skill_text("other", "two")),
                Since::Fetched | Since::Synced => Some(skill_text("other", "one")),
            };
            for machine in [&p.a, &p.b] {
                assert_eq!(
                    machine.keeps("notes"),
                    Some(skill_text("notes", "one")),
                    "{case}"
                );
                assert_eq!(machine.keeps("other"), other, "{case}");
            }
        }
    }
}

#[test]
fn a_race_lost_on_the_server_is_one_more_round() {
    // Before anything was sent, the branch of the repository does not exist.
    for sent_before in [false, true] {
        let p = pair();
        if sent_before {
            p.a.write("base", "one");
            run(&p.a);
            run(&p.b);
        }
        p.b.write("audit", "one");
        let text = skill_text("notes", "raced");
        let script = format!(
            "#!/bin/sh\nrm \"$0\"\nunset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE\ncd '{}' || exit 1\n\
             mkdir -p skills/notes && printf '%s' '{text}' > skills/notes/SKILL.md\n\
             git add skills/notes && git commit --quiet -m notes && git push --quiet origin HEAD:main\n",
            p.a.layout().repo()
        );
        write_executable(&p.b.layout().repo().join(".git/hooks/pre-push"), &script);
        p.b.repo_git(&["config", "core.hooksPath", ".git/hooks"]);

        let result = run(&p.b);

        assert_eq!(
            result.received,
            moves(&[("notes", Change::Added)]),
            "{sent_before}"
        );
        assert_eq!(
            result.sent,
            moves(&[("audit", Change::Added)]),
            "{sent_before}"
        );
    }
}

#[test]
fn what_an_interrupted_removal_left_goes_away() {
    let machine = Machine::new();
    let left = machine.layout().staging().join("removed-old");

    fs::ensure_dir(&left).unwrap();
    run(&machine);
    assert!(!fs::exists(&left).unwrap());

    fs::ensure_dir(&left).unwrap();
    crate::action::global::initialize(&machine.ctx, &Default::default()).unwrap();
    assert!(!fs::exists(&left).unwrap());
}

#[test]
fn a_skill_turned_off_stays_off_while_its_header_is_broken() {
    let machine = Machine::new();
    machine.author("notes");
    let input = ToggleInput {
        skill: "notes".to_owned(),
    };
    crate::action::global::disable(&machine.ctx, &input).unwrap();
    let file = machine.layout().skill("notes/SKILL.md");
    let good = fs::read_text(&file).unwrap().unwrap();
    let broken = "---\nname: notes\ndescription: Use when: x: y\n---\n";
    fs::write_text(&file, broken).unwrap();

    run(&machine);
    fs::write_text(&file, &good).unwrap();
    run(&machine);

    let config = Global::read(&machine.ctx).unwrap().config;
    assert!(config.disabled.contains("notes"));
    assert_eq!(machine.reads("notes"), None);
}

#[test]
fn an_error_after_everything_was_sent_is_only_a_warning() {
    let p = pair();
    p.a.write("notes", "one");
    let index = p.a.layout().repo().join(".git/index");
    // The second line cleared is the one of the push.
    let ctx = Hook::ctx(&p.a.ctx, move |step, count| {
        if step == "clear" && count == 2 {
            fs::write_text(&index, "not an index").unwrap();
        }
    });

    let result = sync(&ctx).unwrap();

    assert_eq!(result.value.sent, moves(&[("notes", Change::Added)]));
    let warning = result.warnings.first().unwrap();
    assert_eq!(warning.subject, "skills", "{warning:?}");
}
