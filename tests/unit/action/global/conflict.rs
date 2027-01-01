#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use camino::{Utf8Path, Utf8PathBuf};

use super::*;
use crate::action::global::fixture::{
    Machine, bare, commit_to, pair, paste, separates_case, skill_text,
};
use crate::action::global::sync::{described, sync};
use crate::error::Warning;
use crate::infra::fs;
use crate::test_support::{canonical_temp_dir, git};

const FILE: &str = "100644";
const LINK: &str = "120000";

fn repository() -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = canonical_temp_dir();
    let remote = bare(&root);
    (guard, remote)
}

fn linked(remote: &Utf8Path) -> Machine {
    let machine = Machine::in_folder("my home");
    machine.link(remote);
    machine
}

fn run(machine: &Machine) {
    sync(&machine.ctx).unwrap();
}

fn refused(machine: &Machine) -> Failure {
    sync(&machine.ctx).unwrap_err()
}

fn command_of(failure: &Failure, index: usize) -> String {
    failure.fix_actions[index].command.clone().unwrap()
}

/// Everything a refusal must leave as it was.
fn state(machine: &Machine) -> (Option<String>, Vec<Utf8PathBuf>, Vec<String>) {
    let skills = machine.layout().skills();
    let mut files = Vec::new();
    for entry in fs::read_dir(&skills).unwrap() {
        files.push(entry);
    }
    let links = fs::read_dir(&machine.home.join(".claude/skills"))
        .unwrap_or_default()
        .iter()
        .map(|link| format!("{link}: {:?}", fs::read_symlink(link).unwrap()))
        .collect();
    (machine.head(), files, links)
}

#[test]
fn names_this_disk_takes_for_one_are_refused_before_anything_changes() {
    for merging in [false, true] {
        let (_guard, remote) = repository();
        let machine = linked(&remote);
        machine.write("audit", "one");
        run(&machine);
        if merging {
            machine.write("audit", "two");
        }
        let (upper, lower) = (skill_text("Notes", "up"), skill_text("notes", "low"));
        commit_to(
            &remote,
            &[
                (FILE, "skills/audit/SKILL.md", &skill_text("audit", "one")),
                (FILE, "skills/Notes/SKILL.md", &upper),
                (FILE, "skills/notes/SKILL.md", &lower),
            ],
        );
        let repo = machine.layout().repo();
        // A disk that separates the two is made to answer like one that does
        // not: the sync asks it for `.git` under another case.
        let separates = separates_case(&repo);
        if separates {
            fs::create_symlink(&repo.join(".git"), &repo.join(".GIT")).unwrap();
        }
        // The first refusal commits what changed here; the next one nothing.
        refused(&machine);
        let before = state(&machine);

        let failure = refused(&machine);

        assert_eq!(failure.code, "skill.global.same_name", "{merging}");
        assert_eq!(
            failure.what,
            "this disk cannot tell these names apart: `skills/Notes` and `skills/notes`"
        );
        assert_eq!(
            failure.expected.as_deref(),
            Some(
                "names that differ by more than upper and lower case, or how an accent is written"
            )
        );
        assert_eq!(failure.actual.as_deref(), Some(UNTOUCHED));
        assert_eq!(
            failure.fix_actions[0].what,
            format!(
                "Rename all but one of each set of names: in `{repo}` when only this machine has it, otherwise in the repository. Then sync again."
            )
        );
        assert_eq!(state(&machine), before, "{merging}");
        if separates {
            fs::remove_path(&repo.join(".GIT")).unwrap();
            run(&machine);
            assert_eq!(machine.reads("Notes"), Some(upper));
            assert_eq!(machine.reads("notes"), Some(lower));
        }
    }
}

#[test]
fn a_rename_that_only_changes_the_case_arrives() {
    let (_guard, remote) = repository();
    let machine = linked(&remote);
    machine.write("notes", "one");
    run(&machine);
    // Only `skills/Notes` stays in the tree of the next commit.
    let text = skill_text("Notes", "one");
    commit_to(&remote, &[(FILE, "skills/Notes/SKILL.md", &text)]);

    let result = sync(&machine.ctx).unwrap().value;

    assert_eq!(
        described(&result.received),
        "Notes (added), notes (removed)"
    );
    assert_eq!(machine.reads("Notes"), Some(text));
    let next = sync(&machine.ctx).unwrap().value;
    assert!(next.received.is_empty() && next.sent.is_empty());
}

#[test]
fn a_repository_whose_skills_is_not_a_folder_is_refused() {
    for mode in [LINK, FILE] {
        for sending in [false, true] {
            let (_guard, remote) = repository();
            commit_to(&remote, &[(mode, "skills", "elsewhere")]);
            let machine = linked(&remote);
            if sending {
                machine.write("notes", "one");
            }

            let failure = refused(&machine);

            assert_eq!(failure.code, "skill.global.not_a_folder", "{mode}");
            assert_eq!(
                failure.fix_actions[0].what,
                "Make `skills` a folder in the repository, then sync again."
            );
            assert_eq!(machine.keeps("notes").is_some(), sending);
        }
    }
}

/// Here `notes` got a new file; in the repository it became a file.
fn folder_against_file() -> (tempfile::TempDir, Machine, Machine, Failure) {
    let (guard, remote) = repository();
    let (here, there) = (linked(&remote), linked(&remote));
    here.write("notes", "one");
    run(&here);
    run(&there);
    fs::remove_path(&there.layout().skill("notes")).unwrap();
    fs::write_text(&there.layout().skill("notes"), "a file now").unwrap();
    run(&there);
    fs::write_text(&here.layout().skill("notes/rules.md"), "rules").unwrap();
    let failure = refused(&here);
    (guard, here, there, failure)
}

#[test]
fn a_folder_and_a_file_of_one_name_are_a_conflict_with_commands_that_work() {
    let (_guard, here, _there, failure) = folder_against_file();
    assert_eq!(failure.code, "skill.global.conflict");
    assert_eq!(
        failure.what,
        "changed on this machine and in the repository: notes"
    );
    paste(&command_of(&failure, 0));
    run(&here);
    assert_eq!(
        fs::read_text(&here.layout().skill("notes")).unwrap(),
        Some("a file now".to_owned())
    );

    let (_guard, here, there, failure) = folder_against_file();
    for index in [0, 1] {
        paste(&command_of(&failure, index));
        run(&here);
    }
    run(&there);
    for machine in [&here, &there] {
        assert_eq!(machine.keeps("notes"), Some(skill_text("notes", "one")));
        assert_eq!(
            fs::read_text(&machine.layout().skill("notes/rules.md")).unwrap(),
            Some("rules".to_owned())
        );
    }
}

#[test]
fn a_commit_this_disk_cannot_hold_changes_nothing_here() {
    let (_guard, remote) = repository();
    let machine = linked(&remote);
    machine.write("notes", "one");
    run(&machine);
    let before = state(&machine);
    let long = format!("skills/{}/SKILL.md", "a".repeat(300));
    commit_to(
        &remote,
        &[
            (FILE, "skills/notes/SKILL.md", &skill_text("notes", "two")),
            (FILE, &long, "text"),
        ],
    );

    refused(&machine);

    assert_eq!(state(&machine), before);
    assert_eq!(machine.reads("notes"), Some(skill_text("notes", "one")));
}

#[test]
fn a_suggested_command_touches_only_the_skill_it_names() {
    let (_guard, remote) = repository();
    let (here, there) = (linked(&remote), linked(&remote));
    here.write("no*", "one");
    here.write("notes", "one");
    run(&here);
    run(&there);
    there.write("no*", "there");
    run(&there);
    here.write("no*", "here");
    let failure = refused(&here);
    assert_eq!(
        failure.what,
        "changed on this machine and in the repository: no*"
    );
    here.write("notes", "an edit");

    for index in [0, 1] {
        paste(&command_of(&failure, index));
        assert_eq!(here.keeps("notes"), Some(skill_text("notes", "an edit")));
    }
}

type Told = (&'static str, String, String, bool);

fn told(warning: Warning) -> Told {
    let advisory = warning.is_advisory();
    (warning.code, warning.subject, warning.what, advisory)
}

fn own_repository(id: &str, folder: &Utf8Path) -> Told {
    told(Warning::new(
        "skill.global.own_repository",
        id,
        format!(
            "`{id}` is a git repository of its own, so it stays on this machine. To send it, delete `{folder}/.git`"
        ),
    ))
}

#[test]
fn a_skill_that_is_a_repository_of_its_own_does_not_stop_the_others() {
    let (_guard, remote) = repository();
    let machine = linked(&remote);
    for id in ["audit", "committed", "empty", "pointed"] {
        machine.write(id, "one");
    }
    let layout = machine.layout();
    git(&layout.skill("empty"), &["init", "-q"]);
    let committed = layout.skill("committed");
    git(&committed, &["init", "-q"]);
    git(&committed, &["add", "-A"]);
    git(&committed, &["commit", "-qm", "x"]);
    fs::write_text(&layout.skill("pointed/.git"), "gitdir: /nonexistent\n").unwrap();
    let project = machine.home.join("project");
    fs::ensure_dir(&project).unwrap();
    git(&project, &["init", "-q"]);
    fs::create_symlink(&project, &layout.skill("linked")).unwrap();

    let result = sync(&machine.ctx).unwrap();

    let expected =
        ["committed", "empty", "pointed"].map(|id| own_repository(id, &layout.skill(id)));
    let warned = result
        .warnings
        .into_iter()
        .filter(|warning| warning.code == "skill.global.own_repository")
        .map(told)
        .collect::<Vec<_>>();
    assert_eq!(warned, expected);
    assert_eq!(described(&result.value.sent), "audit (added)");
    let sent = crate::git::linked::files(&layout.repo(), "HEAD").unwrap();
    assert_eq!(sent, ["skills/audit/SKILL.md", "skills/linked"]);

    let (_guard, remote) = repository();
    let machine = linked(&remote);
    machine.write("notes", "one");
    let skills = machine.layout().skills();
    git(&skills, &["init", "-q"]);

    let result = sync(&machine.ctx).unwrap();

    let warned = result.warnings.into_iter().map(told).collect::<Vec<_>>();
    assert_eq!(warned, [own_repository("skills", &skills)]);
    assert!(result.value.sent.is_empty());
}

/// Make `dir` a repository, with one file and, if asked, a commit of it.
fn nest(dir: &Utf8Path, committed: bool) {
    fs::ensure_dir(dir).unwrap();
    fs::write_text(&dir.join("file.md"), "nested").unwrap();
    git(dir, &["init", "-q"]);
    if committed {
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-qm", "x"]);
    }
}

#[test]
fn a_skill_holding_a_repository_does_not_stop_the_others() {
    let (_guard, remote) = repository();
    let machine = linked(&remote);
    for id in ["audit", "committed", "empty", "ignored"] {
        machine.write(id, "one");
    }
    let layout = machine.layout();
    let committed = layout.skill("committed").join("vendor");
    let empty = layout.skill("empty").join("deep/vendor");
    nest(&committed, true);
    nest(&empty, false);
    nest(&layout.skill("ignored").join("vendor"), false);
    fs::write_text(&layout.skill("ignored").join(".gitignore"), "vendor/\n").unwrap();

    let result = sync(&machine.ctx).unwrap();

    let expected = [("committed", &committed), ("empty", &empty)].map(|(id, folder)| {
        told(Warning::new(
            "skill.global.own_repository",
            id,
            format!(
                "`{id}` holds a git repository in `{folder}`, so it stays on this machine. To send it, delete `{folder}/.git`"
            ),
        ))
    });
    let warned = result.warnings.into_iter().map(told).collect::<Vec<_>>();
    assert_eq!(warned, expected);
    assert_eq!(
        described(&result.value.sent),
        "audit (added), ignored (added)"
    );
}

#[test]
fn a_repository_inside_a_shared_skill_is_refused() {
    for committed in [false, true] {
        let (_guard, remote) = repository();
        let machine = linked(&remote);
        machine.write("notes", "one");
        run(&machine);
        let folder = machine.layout().skill("notes").join("vendor");
        nest(&folder, committed);
        let before = state(&machine);

        let failure = refused(&machine);

        assert_eq!(failure.code, "skill.global.nested_repository");
        assert_eq!(
            failure.what,
            format!("git repositories inside skills that are already shared: `{folder}`")
        );
        assert_eq!(state(&machine), before, "{committed}");
        fs::remove_path(&folder.join(".git")).unwrap();
        let result = sync(&machine.ctx).unwrap().value;
        assert_eq!(described(&result.sent), "notes (updated)");
    }
}

#[test]
fn a_conflict_outside_the_skills_is_left_to_the_person() {
    let machine = Machine::new();
    let global = Global::read(&machine.ctx).unwrap();
    let paths = [
        "skills/notes/SKILL.md",
        "README.md",
        "skills/notes/rules.md",
    ]
    .map(Utf8PathBuf::from);

    let failure = global.conflict("abc", &paths, &Env::default());

    assert_eq!(
        failure.what,
        "changed on this machine and in the repository: notes, README.md"
    );
    assert_eq!(failure.fix_actions.len(), 1);
    assert_eq!(failure.fix_actions[0].command, None);
}

#[test]
fn keeping_yours_leaves_a_env_that_only_the_repository_has() {
    // The second name is also a glob. A `.env` can be there when the conflict is
    // told, or arrive after it.
    for id in ["gmail", "no*"] {
        for late in [false, true] {
            let case = format!("{id} {late}");
            let p = pair();
            p.a.write(id, "one");
            run(&p.a);
            run(&p.b);
            let folder = format!("skills/{id}");
            let commit_env = |file: &str| {
                let path = p.a.layout().skill(id).join(file);
                fs::ensure_dir(path.parent().unwrap()).unwrap();
                fs::write_text(&path, "A=1").unwrap();
                let spec = format!(":(literal){folder}/{file}");
                p.a.repo_git(&["add", "-f", &spec]);
                p.a.repo_git(&["commit", "-qm", "by hand"]);
            };
            p.a.write(id, "there");
            if !late {
                commit_env(".env");
                commit_env("deep/.env");
            }
            run(&p.a);
            p.b.write(id, "here");
            let failure = refused(&p.b);
            if late {
                commit_env(".env");
                commit_env("deep/.env");
                run(&p.a);
            }

            paste(&command_of(&failure, 0));
            run(&p.b);
            // Filled in here: git never had this text.
            fs::write_text(&p.b.layout().skill(id).join(".env"), "TOKEN").unwrap();
            paste(&command_of(&failure, 1));
            run(&p.b);
            run(&p.a);

            for (machine, text) in [(&p.a, "A=1"), (&p.b, "TOKEN")] {
                assert_eq!(machine.keeps(id), Some(skill_text(id, "here")), "{case}");
                let skill = machine.layout().skill(id);
                let env = fs::read_text(&skill.join(".env")).unwrap();
                assert_eq!(env.as_deref(), Some(text), "{case}");
                assert!(fs::exists(&skill.join("deep/.env")).unwrap(), "{case}");
            }
            let sent = crate::git::linked::files(&p.a.layout().repo(), "origin/HEAD").unwrap();
            assert!(sent.contains(&format!("{folder}/.env").into()), "{case}");
        }
    }
}

const ENVS: [&str; 2] = [".env", "deep/.env"];

/// Commit `text` as each `.env` of `notes`, by hand.
fn commit_envs(machine: &Machine, text: &str) {
    for file in ENVS {
        write_env(machine, file, text);
        machine.repo_git(&["add", "-f", &format!("skills/notes/{file}")]);
    }
    machine.repo_git(&["commit", "-qm", "by hand"]);
}

fn write_env(machine: &Machine, file: &str, text: &str) {
    let path = machine.layout().skill("notes").join(file);
    fs::ensure_dir(path.parent().unwrap()).unwrap();
    fs::write_text(&path, text).unwrap();
}

fn envs(machine: &Machine) -> [Option<String>; 2] {
    ENVS.map(|file| fs::read_text(&machine.layout().skill("notes").join(file)).unwrap())
}

#[test]
fn keeping_theirs_writes_only_the_env_that_is_missing_when_it_runs() {
    for filled in [false, true] {
        let p = pair();
        p.a.write("notes", "one");
        run(&p.a);
        run(&p.b);
        p.a.write("notes", "there");
        // A file only this side has, which keeping theirs deletes.
        let extra = p.b.layout().skill("notes").join("extra.md");
        commit_envs(&p.a, "A=1");
        run(&p.a);
        p.b.write("notes", "here");
        fs::write_text(&extra, "extra").unwrap();
        let failure = refused(&p.b);
        assert_eq!(failure.code, "skill.global.conflict");
        if filled {
            for file in ENVS {
                write_env(&p.b, file, "TOKEN");
            }
        }

        paste(&command_of(&failure, 0));

        let text = if filled { "TOKEN" } else { "A=1" };
        assert_eq!(envs(&p.b), [text; 2].map(|text| Some(text.to_owned())));
        assert!(!fs::exists(&extra).unwrap(), "{filled}");
        run(&p.b);
        run(&p.a);
        assert_eq!(p.a.keeps("notes"), Some(skill_text("notes", "there")));
        assert_eq!(envs(&p.a), [Some("A=1".to_owned()), Some("A=1".to_owned())]);
    }
}

#[test]
fn keeping_yours_writes_only_the_env_that_is_missing_when_it_runs() {
    // Whether this machine had its `.env` when the conflict was told, and
    // whether it has one when the command runs.
    for (there, filled) in [(true, true), (false, true), (false, false)] {
        let case = format!("{there} {filled}");
        let p = pair();
        p.a.write("notes", "one");
        commit_envs(&p.a, "A=1");
        run(&p.a);
        run(&p.b);
        p.a.write("notes", "there");
        commit_envs(&p.a, "A=2");
        run(&p.a);
        p.b.write("notes", "here");
        let remove_envs = || {
            for file in ENVS {
                let path = p.b.layout().skill("notes").join(file);
                if fs::exists(&path).unwrap() {
                    fs::remove_path(&path).unwrap();
                }
            }
        };
        let mut failure = refused(&p.b);
        assert_eq!(failure.code, "skill.global.conflict", "{case}");
        if !there {
            // A sync commits that a `.env` is gone before it looks, so the
            // message for one that is missing is put together here.
            remove_envs();
            let repo = p.b.layout().repo();
            let paths = [Utf8PathBuf::from("skills/notes/SKILL.md")];
            let ours = crate::git::linked::commit(&repo, crate::git::linked::UNSENT)
                .unwrap()
                .unwrap();
            let env = super::super::clash::env_of(&repo, &ours, "origin/HEAD", &paths).unwrap();
            assert_eq!(env.missing.len(), ENVS.len());
            let global = Global::read(&p.b.ctx).unwrap();
            failure = global.conflict(&ours, &paths, &env);
            // No subshell, which fish does not take.
            let command = command_of(&failure, 1);
            assert!(!command.contains("&& ("), "{command}");
        }
        paste(&command_of(&failure, 0));
        run(&p.b);
        remove_envs();
        if filled {
            for file in ENVS {
                write_env(&p.b, file, "TOKEN");
            }
        }

        paste(&command_of(&failure, 1));

        let text = if filled { "TOKEN" } else { "A=1" };
        assert_eq!(envs(&p.b), [text; 2].map(|text| Some(text.to_owned())));
        run(&p.b);
        run(&p.a);
        assert_eq!(p.a.keeps("notes"), Some(skill_text("notes", "here")));
        assert_eq!(envs(&p.a), [Some("A=2".to_owned()), Some("A=2".to_owned())]);
    }
}

#[test]
fn bringing_back_a_removal_deletes_no_env_whose_text_git_does_not_have() {
    let p = pair();
    p.a.write("notes", "one");
    commit_envs(&p.a, "A=1");
    run(&p.a);
    run(&p.b);
    fs::remove_path(&p.b.layout().skill("notes")).unwrap();
    p.a.write("notes", "there");
    run(&p.a);
    let failure = refused(&p.b);
    paste(&command_of(&failure, 0));
    run(&p.b);
    write_env(&p.b, ".env", "TOKEN");

    let out = std::process::Command::new("sh")
        .args(["-c", &command_of(&failure, 1)])
        .output()
        .unwrap();

    assert!(!out.status.success());
    assert_eq!(p.b.keeps("notes"), Some(skill_text("notes", "there")));
    assert_eq!(
        envs(&p.b),
        ["TOKEN", "A=1"].map(|text| Some(text.to_owned()))
    );
    let told = &failure.fix_actions[1].what;
    assert!(told.contains("move your `.env` somewhere else"), "{told}");

    // What the message says to do then.
    let moved = p.b.home.join("moved.env");
    fs::write_text(&moved, "TOKEN").unwrap();
    fs::remove_path(&p.b.layout().skill("notes").join(".env")).unwrap();
    paste(&command_of(&failure, 1));

    assert_eq!(p.b.keeps("notes"), None);
    assert_eq!(envs(&p.b), [None, None]);
}

#[test]
fn an_unchanged_env_follows_the_repository_after_keeping_theirs() {
    for removed in [false, true] {
        let p = pair();
        p.a.write("notes", "one");
        commit_envs(&p.a, "A=1");
        run(&p.a);
        run(&p.b);
        p.a.write("notes", "there");
        if removed {
            p.a.repo_git(&["rm", "-rq", "--cached", "skills/notes/.env"]);
            p.a.repo_git(&["rm", "-rq", "--cached", "skills/notes/deep/.env"]);
            p.a.repo_git(&["commit", "-qm", "by hand"]);
        } else {
            commit_envs(&p.a, "A=2");
        }
        run(&p.a);
        p.b.write("notes", "here");

        paste(&command_of(&refused(&p.b), 0));
        run(&p.b);

        let text = (!removed).then(|| "A=2".to_owned());
        assert_eq!(envs(&p.b), [text.clone(), text], "{removed}");
    }
}

/// Change only the case of a name, on any disk: through a name of its own.
fn recase(machine: &Machine, from: &str, to: &str) {
    let from = format!("skills/notes/{from}");
    machine.repo_git(&["mv", &from, "skills/notes/passing"]);
    machine.repo_git(&["mv", "skills/notes/passing", &format!("skills/notes/{to}")]);
}

#[test]
fn a_file_whose_name_only_changed_case_is_kept_whatever_side_is_chosen() {
    for (old, new) in [
        ("README.md", "readme.md"),
        ("readme.md", "README.md"),
        ("Docs/a.md", "docs/a.md"),
    ] {
        for picks in [1, 2] {
            let case = format!("{old} {new} {picks}");
            let p = pair();
            p.a.write("notes", "one");
            let skill = p.a.layout().skill("notes");
            fs::ensure_dir(skill.join(old).parent().unwrap()).unwrap();
            fs::write_text(&skill.join(old), "one").unwrap();
            run(&p.a);
            run(&p.b);
            // `Docs` is a folder: it is its name that changes.
            let top = |name: &str| name.split('/').next().unwrap().to_owned();
            recase(&p.a, &top(old), &top(new));
            run(&p.a);
            fs::write_text(&p.b.layout().skill("notes").join(old), "here").unwrap();

            let failure = refused(&p.b);

            assert_eq!(failure.code, "skill.global.conflict", "{case}");
            for index in 0..picks {
                paste(&command_of(&failure, index));
                run(&p.b);
            }
            run(&p.a);
            let (name, text) = if picks == 2 {
                (old, "here")
            } else {
                (new, "one")
            };
            for machine in [&p.a, &p.b] {
                let file = machine.layout().skill("notes").join(name);
                let kept = fs::read_text(&file).unwrap();
                assert_eq!(kept.as_deref(), Some(text), "{case}");
            }
        }
    }
}

/// The commits reachable from `revision` in `repo` that add or take away
/// `text`.
fn commits_with(repo: &Utf8Path, revision: &str, text: &str) -> String {
    let found = std::process::Command::new("git")
        .args(["-C", repo.as_str(), "log", "--oneline", revision])
        .arg(format!("-S{text}"))
        .output()
        .unwrap();
    assert!(found.status.success(), "{found:?}");
    String::from_utf8(found.stdout).unwrap()
}

fn git_says(machine: &Machine, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(["-C", machine.layout().repo().as_str()])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// Both machines have `notes`, which the first one then changes and sends, and
/// the second one changes too.
fn diverged() -> crate::action::global::fixture::Pair {
    let p = pair();
    p.a.write("notes", "one");
    run(&p.a);
    run(&p.b);
    p.a.write("notes", "there");
    run(&p.a);
    p.b.write("notes", "here");
    p
}

#[test]
fn text_deleted_after_a_conflict_never_reaches_the_repository() {
    let p = diverged();
    p.b.write("draft", "PRIVATE-TEXT");
    let head = p.b.head();

    let failure = refused(&p.b);

    assert_eq!(failure.code, "skill.global.conflict");
    assert_eq!(p.b.head(), head);
    assert_eq!(p.b.keeps("notes"), Some(skill_text("notes", "here")));
    assert_eq!(
        p.b.keeps("draft"),
        Some(skill_text("draft", "PRIVATE-TEXT"))
    );
    assert_eq!(git_says(&p.b, &["diff", "--cached", "--name-only"]), "");
    let repo = p.b.layout().repo();
    assert!(!fs::exists(&repo.join(".git/ivar-sync-start")).unwrap());

    fs::remove_path(&p.b.layout().skill("draft")).unwrap();
    paste(&command_of(&failure, 0));
    run(&p.b);

    assert_eq!(commits_with(&p.remote, "--all", "PRIVATE-TEXT"), "");
    let kept = commits_with(&repo, "refs/ivar/global/unsent", "PRIVATE-TEXT");
    assert_ne!(kept, "");

    // The kept commit is what brings this machine's version back.
    paste(&command_of(&failure, 1));
    run(&p.b);
    run(&p.a);
    assert_eq!(p.a.keeps("notes"), Some(skill_text("notes", "here")));
    assert_eq!(commits_with(&p.remote, "--all", "PRIVATE-TEXT"), "");
}

#[test]
fn a_file_ignored_after_a_refused_sync_is_not_sent() {
    let p = diverged();
    p.b.write("fresh", "one");
    let secret = p.b.layout().skill("fresh/secret.txt");
    fs::write_text(&secret, "PRIVATE-TEXT").unwrap();
    let failure = refused(&p.b);
    fs::write_text(&p.b.layout().skill("fresh/.gitignore"), "secret.txt\n").unwrap();

    paste(&command_of(&failure, 0));
    run(&p.b);

    assert_eq!(commits_with(&p.remote, "--all", "PRIVATE-TEXT"), "");
    run(&p.a);
    assert!(p.a.keeps("fresh").is_some());
    assert!(!fs::exists(&p.a.layout().skill("fresh/secret.txt")).unwrap());
    assert!(fs::exists(&secret).unwrap());
}

#[test]
fn what_was_staged_before_a_refused_sync_stays_as_it_was() {
    let p = diverged();
    let readme = p.b.layout().repo().join("README.md");
    for (id, path) in [("draft", "skills/draft/SKILL.md"), ("", "README.md")] {
        if id.is_empty() {
            fs::write_text(&readme, "staged\n").unwrap();
        } else {
            p.b.write(id, "staged");
        }
        p.b.repo_git(&["add", path]);
    }
    p.b.write("draft", "later");
    fs::write_text(&readme, "later\n").unwrap();

    refused(&p.b);

    assert_eq!(
        git_says(&p.b, &["diff", "--cached", "--name-only"]),
        "README.md\nskills/draft/SKILL.md\n"
    );
    assert_eq!(git_says(&p.b, &["show", ":README.md"]), "staged\n");
    assert_eq!(
        git_says(&p.b, &["show", ":skills/draft/SKILL.md"]),
        skill_text("draft", "staged")
    );
    assert_eq!(p.b.keeps("draft"), Some(skill_text("draft", "later")));
}

#[test]
fn a_refused_first_sync_leaves_no_commit() {
    let p = pair();
    p.a.write("notes", "there");
    run(&p.a);
    p.b.write("notes", "here");
    p.b.write("draft", "one");
    let readme = p.b.layout().repo().join("README.md");
    fs::write_text(&readme, "staged\n").unwrap();
    p.b.repo_git(&["add", "README.md"]);

    let failure = refused(&p.b);

    assert_eq!(failure.code, "skill.global.conflict");
    assert_eq!(p.b.head(), None);
    assert_eq!(git_says(&p.b, &["ls-files"]), "README.md\n");
    assert_eq!(p.b.keeps("draft"), Some(skill_text("draft", "one")));
}
