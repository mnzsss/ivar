//! Syncs that cannot simply finish: each one does, or says how.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::action::global::fixture::{Hook, Machine, Pair, moves, pair, paste, run, skill_text};
use crate::action::skill::toggle::ToggleInput;
use crate::infra::fs;
use crate::test_support::write_executable;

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

#[test]
fn what_the_repository_refuses_can_be_taken_out() {
    for sent_before in [false, true] {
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

        assert_eq!(failure.code, "skill.global.push_refused", "{sent_before}");
        let actual = failure.actual.as_deref().unwrap();
        assert!(actual.contains("that word is not allowed"), "{actual}");
        fs::remove_path(&secret).unwrap();
        p.a.write("audit", "one");
        let failure = sync(&p.a.ctx).unwrap_err();
        assert_eq!(failure.code, "skill.global.push_refused", "{sent_before}");

        paste(
            failure
                .fix_actions
                .first()
                .unwrap()
                .command
                .as_deref()
                .unwrap(),
        );

        assert_eq!(
            run(&p.a).sent,
            moves(&[("audit", Change::Added), ("notes", Change::Added)]),
            "{sent_before}"
        );
        run(&p.b);
        assert!(p.b.reads("notes").is_some() && p.b.reads("audit").is_some());
    }
}

/// What is done about the refused file before pasting, with nothing else
/// pending and no sync in between.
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
            assert_eq!(failure.code, "skill.global.push_refused", "{case}");
            match taken {
                TakenOut::NewFile => fs::remove_path(&secret).unwrap(),
                TakenOut::NewSkill => fs::remove_path(&p.a.layout().skill("notes")).unwrap(),
                TakenOut::Edit => p.a.write("base", "one"),
            }

            let command = failure.fix_actions.first().unwrap().command.as_deref();
            paste(command.unwrap());
            run(&p.a);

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

#[test]
fn the_way_out_leaves_out_of_git_what_was_taken_out_of_it() {
    for synced_since in [false, true] {
        let p = pair();
        p.a.write("base", "one");
        let config = p.a.layout().skill("base/config.json");
        fs::write_text(&config, "one").unwrap();
        run(&p.a);
        write_executable(&p.remote.join("hooks/pre-receive"), REFUSE);
        fs::write_text(&config, "FORBIDDEN").unwrap();
        let mut failure = sync(&p.a.ctx).unwrap_err();
        fs::write_text(&p.a.layout().skill("base/.gitignore"), "config.json\n").unwrap();
        p.a.repo_git(&["rm", "--quiet", "--cached", "skills/base/config.json"]);
        if synced_since {
            failure = sync(&p.a.ctx).unwrap_err();
        }
        assert_eq!(failure.code, "skill.global.push_refused", "{synced_since}");

        let command = failure.fix_actions.first().unwrap().command.as_deref();
        paste(command.unwrap());
        run(&p.a);
        run(&p.b);

        let kept = fs::read_text(&config).unwrap();
        assert_eq!(kept.as_deref(), Some("FORBIDDEN"), "{synced_since}");
        let other = p.b.layout().skill("base/config.json");
        assert!(!fs::exists(&other).unwrap(), "{synced_since}");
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
