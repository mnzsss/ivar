//! What only this machine has, when a change arrives.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use super::fast_forward;
use super::tests::{put, refusal, sent, text};
use crate::action::global::Change;
use crate::action::global::conflict::UNTOUCHED;
use crate::action::global::fixture::{
    Machine, Pair, commit_to, external, moves, pair, paste, run, separates_case, skill_text,
};
use crate::action::global::sync::sync;
use crate::git::linked::REMOTE_HEAD;
use crate::infra::fs;
use crate::store::global as store;
use crate::test_support::git;

const UNSENT: &str = "skill.global.unsent_file";
const CONFLICT: &str = "skill.global.conflict";
const ENV: &str = "skills/gmail/.env";

/// Commit a file by hand, as no sync does for a `.env`.
fn commit_by_hand(machine: &Machine, path: &str, content: &str) {
    put(machine, path, content);
    machine.repo_git(&["add", "-f", path]);
    machine.repo_git(&["commit", "-qm", "by hand"]);
}

/// Both machines have the skill `id`, and the files in `more` of it.
fn shared(id: &str, more: &[&str]) -> Pair {
    let p = pair();
    p.a.write(id, "one");
    for file in more {
        put(&p.a, &format!("skills/{id}/{file}"), file);
    }
    run(&p.a);
    run(&p.b);
    p
}

/// Both have `gmail` with a `.env` somebody committed, filled in on the second.
fn shared_env() -> Pair {
    let p = pair();
    p.a.write("gmail", "one");
    commit_by_hand(&p.a, ENV, "TOKEN=");
    run(&p.a);
    run(&p.b);
    put(&p.b, ENV, "TOKEN=mine");
    p
}

/// A repository of the second machine at `folder`, beside a private file and
/// one its rules ignore.
fn own_tool(machine: &Machine, folder: &str) {
    machine.write("tool", "mine");
    put(machine, "skills/tool/private.md", "mine");
    put(machine, "skills/tool/data.json", "mine");
    put(machine, "skills/tool/.gitignore", "data.json\n");
    let folder = machine.layout().repo().join(folder);
    fs::ensure_dir(&folder).unwrap();
    fs::write_text(&folder.join("own.md"), "own").unwrap();
    git(&folder, &["init", "-q"]);
}

fn send_tool(machine: &Machine, id: &str) {
    machine.write(id, "theirs");
    put(machine, &format!("skills/{id}/data.json"), "theirs");
    run(machine);
}

#[test]
fn a_skill_with_the_name_of_a_repository_of_this_machine_waits() {
    for (folder, name) in [
        ("skills/tool", "skills/tool"),
        ("skills/tool/vendor", "skills/tool"),
        ("skills", "skills"),
    ] {
        let p = pair();
        own_tool(&p.b, folder);
        send_tool(&p.a, "tool");
        let head = p.b.head();
        let there = sent(&p.remote);

        let failure = refusal(&p.b);

        assert_eq!(failure.code, "skill.global.repository_in_the_way");
        assert_eq!(
            failure.what,
            format!("skills arrived where this machine has a git repository of its own: `{name}`")
        );
        assert_eq!(
            failure.expected.as_deref(),
            Some("another name for one of the two")
        );
        assert_eq!(failure.actual.as_deref(), Some(UNTOUCHED));
        assert_eq!(failure.fix_actions[0].code, "skill.global.move_repository");
        assert_eq!(p.b.head(), head, "{folder}");
        assert_eq!(sent(&p.remote), there, "{folder}");
        for file in ["private.md", "data.json"] {
            let file = format!("skills/tool/{file}");
            assert_eq!(text(&p.b, &file).as_deref(), Some("mine"), "{folder}");
        }

        let repo = p.b.layout().repo();
        fs::rename(&repo.join(name), &p.b.home.join("moved")).unwrap();
        run(&p.b);

        assert_eq!(
            text(&p.b, "skills/tool/data.json").as_deref(),
            Some("theirs"),
            "{folder}"
        );
    }
}

#[test]
fn a_skill_with_another_name_arrives_beside_a_repository_of_this_machine() {
    let p = pair();
    own_tool(&p.b, "skills/tool");
    send_tool(&p.a, "audit");

    let result = sync(&p.b.ctx).unwrap();

    assert_eq!(result.value.received, moves(&[("audit", Change::Added)]));
    let codes = result
        .warnings
        .iter()
        .map(|warning| warning.code)
        .collect::<Vec<_>>();
    assert_eq!(codes, ["skill.global.own_repository"]);
}

#[test]
fn a_filled_in_env_file_stays_whatever_side_of_a_conflict_is_kept() {
    for picks in [1, 2] {
        let p = shared_env();
        p.a.write("gmail", "there");
        run(&p.a);
        p.b.write("gmail", "here");
        let theirs = p.a.keeps("gmail");
        let ours = p.b.keeps("gmail");

        let failure = refusal(&p.b);

        assert_eq!(failure.code, CONFLICT);
        for action in &failure.fix_actions {
            let end = "If you changed any of these after this message, sync again first and use the new commands.";
            assert!(action.what.ends_with(end), "{}", action.what);
        }
        for action in failure.fix_actions.iter().take(picks) {
            paste(action.command.as_deref().unwrap());
            run(&p.b);
            assert_eq!(text(&p.b, ENV).as_deref(), Some("TOKEN=mine"), "{picks}");
        }
        run(&p.a);
        let chosen = if picks == 2 { ours } else { theirs };
        assert_eq!(p.a.keeps("gmail"), chosen, "{picks}");
        assert_eq!(p.b.keeps("gmail"), chosen, "{picks}");
        assert_eq!(text(&p.a, ENV).as_deref(), Some("TOKEN="), "{picks}");
    }
}

#[test]
fn a_conflict_over_an_env_file_is_left_to_the_person() {
    let p = shared_env();
    commit_by_hand(&p.b, ENV, "TOKEN=mine");
    commit_by_hand(&p.a, ENV, "TOKEN=theirs");
    run(&p.a);

    let failure = refusal(&p.b);

    assert_eq!(failure.code, CONFLICT);
    assert_eq!(
        failure.what,
        format!("changed on this machine and in the repository: {ENV}")
    );
    assert_eq!(failure.fix_actions.len(), 1);
    assert_eq!(failure.fix_actions[0].command, None);
    assert_eq!(
        failure.fix_actions[0].what,
        format!(
            "Merge `origin/HEAD` with git in `{}`, with `--allow-unrelated-histories` if git asks for it: ivar does not choose for a `.env`, or for a file outside `skills/`. Then sync again.",
            p.b.layout().repo()
        )
    );
}

#[test]
fn a_conflict_over_a_skill_that_left_ends_with_an_env_file_filled_in() {
    let p = shared_env();
    p.a.repo_git(&["rm", "-rqf", "skills/gmail"]);
    p.a.repo_git(&["commit", "-qm", "by hand"]);
    run(&p.a);
    p.b.write("gmail", "here");
    let failure = refusal(&p.b);
    assert_eq!(failure.code, CONFLICT);
    paste(failure.fix_actions[0].command.as_deref().unwrap());

    let failure = refusal(&p.b);

    assert_eq!(failure.code, UNSENT);
    assert!(
        failure.what.ends_with("`skills/gmail/.env`"),
        "{}",
        failure.what
    );
    assert_eq!(text(&p.b, ENV).as_deref(), Some("TOKEN=mine"));
    fs::remove_path(&p.b.layout().repo().join(ENV)).unwrap();
    run(&p.b);
    assert!(!fs::exists(&p.b.layout().skill("gmail")).unwrap());
}

#[test]
fn a_file_that_was_never_sent_is_not_replaced() {
    for path in [ENV, "todo.txt"] {
        let p = shared("gmail", &[]);
        commit_by_hand(&p.a, path, "theirs");
        run(&p.a);
        put(&p.b, path, "mine");
        let head = p.b.head();
        let there = sent(&p.remote);

        let failure = refusal(&p.b);

        assert_eq!(failure.code, UNSENT, "{path}");
        assert_eq!(
            failure.what,
            format!("the repository would replace or delete files that were never sent: `{path}`")
        );
        assert_eq!(
            failure.expected.as_deref(),
            Some("nothing of this machine alone in their place")
        );
        assert_eq!(failure.actual.as_deref(), Some(UNTOUCHED));
        assert_eq!(failure.fix_actions[0].code, "skill.global.move_file");
        assert_eq!(
            failure.fix_actions[0].what,
            format!(
                "In `{}`, move each one somewhere else to keep it, or delete it. Then sync again.",
                p.b.layout().repo()
            )
        );
        assert_eq!(p.b.head(), head, "{path}");
        assert_eq!(sent(&p.remote), there, "{path}");
        assert_eq!(text(&p.b, path).as_deref(), Some("mine"));

        fs::remove_path(&p.b.layout().repo().join(path)).unwrap();
        run(&p.b);
        assert_eq!(text(&p.b, path).as_deref(), Some("theirs"));
    }
}

#[test]
fn a_filled_in_env_file_does_not_stop_the_changes_that_leave_it_alone() {
    let p = shared_env();
    p.a.write("gmail", "two");
    run(&p.a);
    p.b.write("audit", "one");

    run(&p.b);

    assert_eq!(p.b.keeps("gmail"), Some(skill_text("gmail", "two")));
    assert_eq!(text(&p.b, ENV).as_deref(), Some("TOKEN=mine"));
}

#[test]
fn a_conflict_waits_while_a_folder_with_an_env_file_would_become_a_file() {
    let p = shared("gmail", &["conf/x"]);
    put(&p.b, "skills/gmail/conf/.env", "mine");
    let conf = p.a.layout().skill("gmail/conf");
    fs::remove_path(&conf).unwrap();
    fs::write_text(&conf, "a file now").unwrap();
    p.a.write("gmail", "there");
    run(&p.a);
    p.b.write("gmail", "here");

    let failure = refusal(&p.b);

    assert_eq!(failure.code, UNSENT);
    assert!(
        failure.what.ends_with("`skills/gmail/conf/.env`"),
        "{}",
        failure.what
    );
}

#[test]
fn a_first_sync_that_was_cut_short_goes_on() {
    let p = pair();
    let files = ["a.md", "b.md", "c.md", "d.md", "e.md", "f.md"];
    p.a.write("gmail", "one");
    for file in files {
        put(&p.a, &format!("skills/gmail/{file}"), file);
    }
    run(&p.a);
    let there = sent(&p.remote);
    p.b.write("gmail", "one");
    put(&p.b, "skills/gmail/a.md", "a.md");

    run(&p.b);

    for file in files {
        let path = format!("skills/gmail/{file}");
        assert_eq!(text(&p.b, &path).as_deref(), Some(file));
    }
    assert_eq!(sent(&p.remote), there);
}

#[test]
fn a_removal_that_was_cut_short_goes_on() {
    let p = shared("gmail", &["a.md", "b.md"]);
    fs::remove_path(&p.a.layout().skill("gmail")).unwrap();
    p.a.write("audit", "one");
    run(&p.a);
    let there = sent(&p.remote);
    for file in ["SKILL.md", "a.md"] {
        fs::remove_path(&p.b.layout().skill("gmail").join(file)).unwrap();
    }

    let result = run(&p.b);

    assert_eq!(result.received.get("gmail"), Some(&Change::Removed));
    assert!(!fs::exists(&p.b.layout().skill("gmail")).unwrap());
    assert_eq!(sent(&p.remote), there);
}

#[test]
fn machines_that_never_synced_still_choose_when_this_one_has_something_else() {
    for (file, content) in [("a.md", "other"), ("mine.md", "mine")] {
        let p = pair();
        p.a.write("gmail", "one");
        put(&p.a, "skills/gmail/a.md", "a.md");
        run(&p.a);
        p.b.write("gmail", "one");
        put(&p.b, &format!("skills/gmail/{file}"), content);

        assert_eq!(refusal(&p.b).code, CONFLICT, "{file}");
    }
}

fn point(machine: &Machine) {
    fs::remove_path(&machine.layout().skill("mail")).unwrap();
    let pointer = store::pointer("mail", &external()).unwrap();
    put(machine, "skills/mail/SKILL.md", &pointer);
}

type Edit = fn(&Machine);

fn add_rules(machine: &Machine) {
    put(machine, "skills/mail/rules.md", "rules");
}

#[test]
fn a_file_added_to_a_skill_that_became_one_from_github_waits_for_the_person() {
    for pointer_first in [true, false] {
        for picks in [1, 2] {
            let p = shared("mail", &[]);
            let (first, second): (Edit, Edit) = if pointer_first {
                (point, add_rules)
            } else {
                (add_rules, point)
            };
            first(&p.a);
            run(&p.a);
            second(&p.b);
            let state =
                |machine: &Machine| (machine.keeps("mail"), text(machine, "skills/mail/rules.md"));
            let theirs = state(&p.a);
            let ours = state(&p.b);

            let failure = refusal(&p.b);

            assert_eq!(failure.code, CONFLICT, "{pointer_first}");
            assert!(failure.what.ends_with(": mail"), "{}", failure.what);
            for action in failure.fix_actions.iter().take(picks) {
                paste(action.command.as_deref().unwrap());
                run(&p.b);
            }
            run(&p.a);
            let chosen = if picks == 2 { ours } else { theirs };
            assert_eq!(state(&p.a), chosen, "{pointer_first} {picks}");
            assert_eq!(state(&p.b), chosen, "{pointer_first} {picks}");
        }
    }
}

#[test]
fn a_conflict_over_a_pointer_ends_when_only_an_env_file_still_differs() {
    let p = pair();
    p.a.write("mail", "one");
    commit_by_hand(&p.a, "skills/mail/.env", "TOKEN=");
    run(&p.a);
    run(&p.b);
    point(&p.a);
    p.a.repo_git(&["rm", "-qf", "--cached", "skills/mail/.env"]);
    p.a.repo_git(&["commit", "-qm", "by hand"]);
    run(&p.a);
    add_rules(&p.b);
    let failure = refusal(&p.b);
    assert_eq!(failure.code, CONFLICT);

    paste(failure.fix_actions[0].command.as_deref().unwrap());
    run(&p.b);

    assert_eq!(p.b.keeps("mail"), p.a.keeps("mail"));
}

#[test]
fn the_same_change_on_both_sides_is_no_conflict() {
    let p = shared("mail", &["a.md"]);
    point(&p.a);
    run(&p.a);
    point(&p.b);

    run(&p.b);

    assert_eq!(p.b.keeps("mail"), p.a.keeps("mail"));
    assert_eq!(text(&p.b, "skills/mail/a.md"), None);
}

const TEMPLATE: &str = "TOKEN=";

/// Both have `gmail` with a `.env` somebody committed, as it was committed.
/// Then the second one removes the skill and the first one changes it, or only
/// its `.env`, and sends that.
fn removed_and_changed(skill: bool, env: bool) -> Pair {
    let p = pair();
    p.a.write("gmail", "one");
    commit_by_hand(&p.a, ENV, TEMPLATE);
    run(&p.a);
    run(&p.b);
    fs::remove_path(&p.b.layout().skill("gmail")).unwrap();
    if skill {
        p.a.write("gmail", "there");
    }
    if env {
        commit_by_hand(&p.a, ENV, "TOKEN=\nURL=");
    }
    run(&p.a);
    p
}

/// Choose with the first `picks` commands and see what every side ends with.
fn choose(p: &Pair, picks: usize, case: &str) {
    let theirs = (p.a.keeps("gmail"), text(&p.a, ENV));

    let failure = refusal(&p.b);

    assert_eq!(failure.code, CONFLICT, "{case}");
    assert_eq!(
        failure.what, "changed on this machine and in the repository: gmail",
        "{case}"
    );
    for action in failure.fix_actions.iter().take(picks) {
        paste(action.command.as_deref().unwrap());
        run(&p.b);
    }
    run(&p.a);
    let chosen = if picks == 2 { (None, None) } else { theirs };
    for machine in [&p.a, &p.b] {
        let has = (machine.keeps("gmail"), text(machine, ENV));
        assert_eq!(has, chosen, "{case}");
    }
    assert_eq!(
        sent(&p.remote).contains(&ENV.to_owned()),
        picks == 1,
        "{case}"
    );
}

#[test]
fn a_removed_skill_comes_back_with_the_env_file_of_the_repository() {
    for env in [false, true] {
        for picks in [1, 2] {
            let p = removed_and_changed(true, env);
            choose(&p, picks, &format!("{env} {picks}"));
        }
    }
}

#[test]
fn a_skill_removed_here_whose_env_file_changed_there_waits_for_the_person() {
    for picks in [1, 2] {
        let p = removed_and_changed(false, true);
        choose(&p, picks, &picks.to_string());
    }
}

#[test]
fn an_env_file_filled_in_after_the_skill_came_back_is_not_sent() {
    for env in [false, true] {
        let p = removed_and_changed(true, env);
        let template = text(&p.a, ENV);
        let failure = refusal(&p.b);
        paste(failure.fix_actions[0].command.as_deref().unwrap());
        put(&p.b, ENV, "TOKEN=mine");

        run(&p.b);
        run(&p.a);
        run(&p.b);

        assert_eq!(text(&p.b, ENV).as_deref(), Some("TOKEN=mine"), "{env}");
        assert_eq!(text(&p.a, ENV), template, "{env}");
        assert!(sent(&p.remote).contains(&ENV.to_owned()), "{env}");
        let found = std::process::Command::new("git")
            .args([
                "-C",
                p.remote.as_str(),
                "log",
                "--all",
                "--oneline",
                "-Smine",
            ])
            .output()
            .unwrap();
        assert!(found.status.success() && found.stdout.is_empty(), "{env}");
    }
}

#[test]
fn a_filled_in_env_file_that_was_moved_away_lets_the_new_one_arrive() {
    for taken_out in [false, true] {
        let p = shared_env();
        if taken_out {
            p.b.repo_git(&["rm", "-q", "--cached", ENV]);
        }
        commit_by_hand(&p.a, ENV, "TOKEN=\nURL=");
        run(&p.a);
        p.b.write("audit", "one");
        let failure = refusal(&p.b);
        assert_eq!(failure.code, UNSENT, "{taken_out}");
        assert!(
            failure.what.ends_with("`skills/gmail/.env`"),
            "{}",
            failure.what
        );
        fs::rename(&p.b.layout().repo().join(ENV), &p.b.home.join("mine.env")).unwrap();

        run(&p.b);
        run(&p.a);

        for machine in [&p.a, &p.b] {
            assert_eq!(
                text(machine, ENV).as_deref(),
                Some("TOKEN=\nURL="),
                "{taken_out}"
            );
        }
        assert_eq!(p.a.keeps("audit"), Some(skill_text("audit", "one")));
        assert!(sent(&p.remote).contains(&ENV.to_owned()), "{taken_out}");
    }
}

#[test]
fn a_removed_skill_left_with_only_a_changed_env_file_is_merged_by_hand() {
    let p = removed_and_changed(false, false);
    p.a.repo_git(&["rm", "-q", "skills/gmail/SKILL.md"]);
    commit_by_hand(&p.a, ENV, "TOKEN=\nURL=");
    run(&p.a);

    let failure = refusal(&p.b);

    assert_eq!(failure.code, CONFLICT);
    assert_eq!(
        failure.what,
        format!("changed on this machine and in the repository: {ENV}")
    );
    assert_eq!(failure.fix_actions[0].code, "skill.global.merge_by_hand");
}

/// Two ways to write `é`: as one character, and as two.
const COMPOSED: &str = "\u{e9}";
const DECOMPOSED: &str = "e\u{301}";

/// The repository has `notes`, with `name` holding `content`.
fn send_note(remote: &camino::Utf8Path, name: &str, content: &str) {
    commit_to(
        remote,
        &[
            (
                "100644",
                "skills/notes/SKILL.md",
                &skill_text("notes", "one"),
            ),
            ("100644", &format!("skills/notes/{name}"), content),
        ],
    );
}

fn text_of(path: &camino::Utf8Path) -> String {
    fs::read_text(path).unwrap().unwrap()
}

#[test]
fn a_file_never_sent_with_another_case_than_one_that_arrives_is_not_replaced() {
    let p = shared("notes", &[]);
    // Outside `skills/`: no sync commits what is added there.
    let (mine, arrives) = ("Todo.txt", "todo.txt");
    commit_by_hand(&p.a, arrives, "theirs");
    run(&p.a);
    put(&p.b, mine, "mine");
    let head = p.b.head();

    if separates_case(&p.b.layout().repo()) {
        run(&p.b);
        assert_eq!(text(&p.b, mine).as_deref(), Some("mine"));
        assert_eq!(text(&p.b, arrives).as_deref(), Some("theirs"));
        return;
    }
    let failure = refusal(&p.b);

    assert_eq!(failure.code, UNSENT);
    assert!(
        failure.what.ends_with(&format!("`{mine}`")),
        "{}",
        failure.what
    );
    assert_eq!(failure.fix_actions[0].code, "skill.global.move_file");
    assert_eq!(p.b.head(), head);
    assert_eq!(text(&p.b, mine).as_deref(), Some("mine"));
}

#[test]
fn a_tracked_file_that_only_changed_spelling_arrives_under_the_new_name() {
    for (old, new) in [
        (
            format!("chave-{COMPOSED}.md"),
            format!("chave-{DECOMPOSED}.md"),
        ),
        (
            format!("chave-{DECOMPOSED}.md"),
            format!("chave-{COMPOSED}.md"),
        ),
        ("Todo.txt".to_owned(), "todo.txt".to_owned()),
    ] {
        let p = pair();
        send_note(&p.remote, &old, "one");
        run(&p.b);
        send_note(&p.remote, &new, "two");

        run(&p.b);
        run(&p.b);

        let skill = p.b.layout().skill("notes");
        let names = fs::read_dir(&skill).unwrap();
        let names = names
            .iter()
            .filter_map(|path| path.file_name())
            .collect::<Vec<_>>();
        assert!(names.contains(&new.as_str()), "{names:?}");
        assert!(!names.contains(&old.as_str()), "{names:?}");
        assert_eq!(text_of(&skill.join(&new)), "two", "{new}");
    }
}

#[test]
fn a_respelled_file_changed_here_that_no_sync_commits_is_refused() {
    let p = pair();
    // Outside `skills/`: no sync commits what changes there.
    let old = format!("chave-{COMPOSED}.md");
    commit_to(&p.remote, &[("100644", &old, "one")]);
    run(&p.b);
    commit_to(
        &p.remote,
        &[("100644", &format!("chave-{DECOMPOSED}.md"), "two")],
    );
    put(&p.b, &old, "mine");
    let head = p.b.head();

    let failure = refusal(&p.b);

    assert_eq!(failure.code, UNSENT, "{}", failure.what);
    assert_eq!(p.b.head(), head);
    assert_eq!(text(&p.b, &old).as_deref(), Some("mine"));
}

#[test]
fn a_respelled_file_taken_away_is_put_back_when_git_does_not_move() {
    let p = pair();
    // Outside `skills/`: no sync commits the names added here.
    let (old, new, other) = ("Todo.txt", "todo.txt", "other.txt");
    commit_to(&p.remote, &[("100644", old, "one")]);
    run(&p.b);
    let repo = p.b.layout().repo();
    // One entry under both names, as on a disk that takes the two for one.
    if separates_case(&repo) {
        std::fs::hard_link(repo.join(old), repo.join(new)).unwrap();
    }
    commit_to(
        &p.remote,
        &[("100644", new, "two"), ("100644", other, "two")],
    );
    put(&p.b, other, "mine");
    crate::git::linked::fetch(&repo).unwrap();
    let head = p.b.head().unwrap();
    let next = crate::git::linked::commit(&repo, REMOTE_HEAD)
        .unwrap()
        .unwrap();

    // One call, as a sync restores again before its next commit.
    let forwarded = fast_forward(&repo, Some(&head), &next).unwrap();

    assert!(forwarded.is_err(), "{forwarded:?}");
    assert_eq!(p.b.head(), Some(head));
    let names = fs::read_dir(&repo).unwrap();
    assert!(
        names.iter().any(|path| path.file_name() == Some(old)),
        "{names:?}"
    );
    assert_eq!(text(&p.b, old).as_deref(), Some("one"));
    assert_eq!(text(&p.b, other).as_deref(), Some("mine"));
}

/// Leave `files` as a sync that stopped after it took them away.
fn taken_away(machine: &Machine, files: &[&str]) {
    let repo = machine.layout().repo();
    let list = files
        .iter()
        .map(|file| format!("{file}\0"))
        .collect::<String>();
    fs::write_text(&repo.join(".git/ivar-taken"), &list).unwrap();
    for file in files {
        fs::remove_file(&repo.join(file)).unwrap();
    }
}

#[test]
fn a_file_a_stopped_sync_took_away_is_restored_before_the_next_commit() {
    let p = shared("notes", &["todo.txt"]);
    let file = "skills/notes/todo.txt";
    taken_away(&p.b, &[file]);

    run(&p.b);

    assert_eq!(text(&p.b, file).as_deref(), Some("todo.txt"));
    assert!(sent(&p.remote).contains(&file.to_owned()));
    assert!(!fs::exists(&p.b.layout().repo().join(".git/ivar-taken")).unwrap());
}

#[test]
fn a_file_taken_away_is_restored_under_the_spelling_head_has() {
    let p = pair();
    let name = format!("chave-{DECOMPOSED}.md");
    send_note(&p.remote, &name, "one");
    run(&p.b);
    let file = format!("skills/notes/{name}");
    taken_away(&p.b, &[&file]);

    run(&p.b);

    assert_eq!(text(&p.b, &file).as_deref(), Some("one"));
}

#[test]
fn files_that_cannot_be_restored_are_all_named_and_wait_for_the_next_sync() {
    let p = shared("notes", &["a.txt", "b.txt"]);
    let files = ["skills/notes/a.txt", "skills/notes/b.txt"];
    taken_away(&p.b, &files);
    let lock = p.b.layout().repo().join(".git/index.lock");
    fs::write_text(&lock, "").unwrap();
    let head = p.b.head();

    let failure = refusal(&p.b);

    assert_eq!(failure.code, "skill.global.not_restored");
    for file in files {
        assert!(failure.what.contains(file), "{}", failure.what);
    }
    assert_eq!(p.b.head(), head);

    fs::remove_file(&lock).unwrap();
    run(&p.b);

    assert_eq!(text(&p.b, files[0]).as_deref(), Some("a.txt"));
    assert_eq!(text(&p.b, files[1]).as_deref(), Some("b.txt"));
}
