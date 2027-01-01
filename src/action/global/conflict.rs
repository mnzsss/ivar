use std::collections::BTreeSet;

use camino::{Utf8Path, Utf8PathBuf};

use super::clash::{Env, is_env};
use super::instructions::PATH;
use super::sync::skill_of;
use super::{Global, word};
use crate::error::{Failure, FixAction};

pub(super) const UNTOUCHED: &str =
    "nothing was received or sent, and the agents keep what they have";

impl Global {
    pub(super) fn conflict(&self, ours: &str, paths: &[Utf8PathBuf], env: &Env) -> Failure {
        // No command settles a `.env` that both sides wrote by hand, so one in
        // conflict counts as a file outside the skills.
        let skill = |path: &Utf8PathBuf| !is_env(path) && skill_of(path).is_some();
        let ids = paths
            .iter()
            .filter(|path| skill(path))
            .filter_map(|path| skill_of(path))
            .collect::<BTreeSet<_>>();
        // A whole file, so either side can be taken, as with a skill.
        let instructions = paths.iter().any(|path| path == PATH).then_some(PATH);
        let others = paths
            .iter()
            .filter(|path| !skill(path) && *path != PATH)
            .map(|path| path.as_str())
            .collect::<BTreeSet<_>>();
        let names = ids
            .iter()
            .chain(&instructions)
            .chain(&others)
            .copied()
            .collect::<Vec<_>>()
            .join(", ");
        let folders = ids
            .iter()
            .map(|id| format!("skills/{id}"))
            .chain(instructions.map(str::to_owned))
            .map(|path| word(&format!(":(literal){path}")))
            .collect::<Vec<_>>()
            .join(" ");
        let mut failure = Failure::blocked(
            "skill.global.conflict",
            format!("changed on this machine and in the repository: {names}"),
        )
        .expected("each one changed on one side only since the last sync")
        .actual(UNTOUCHED);
        if others.is_empty() {
            let repo = word(self.layout.repo().as_str());
            let env_of_skills = |magic: &str, ids: &[String]| {
                ids.iter()
                    .map(|id| {
                        let id = glob_literal(id);
                        format!(" {}", word(&format!(":({magic})skills/{id}/**/.env")))
                    })
                    .collect::<String>()
            };
            let kept = env_of_skills("exclude,glob", &env.kept);
            // With the repository's removal, the `.env` of this machine stays
            // in git too, and the next sync says that it was never sent.
            let removed_there = env_of_skills("exclude,glob", &env.removed_there);
            // Bringing back a removal takes the `.env` with it. `git rm`
            // refuses to delete one whose text git does not have.
            let removed_here = if env.removed_here.is_empty() {
                String::new()
            } else {
                let paths = env_of_skills("glob", &env.removed_here);
                format!("git -C {repo} rm -q --ignore-unmatch --{paths} && ")
            };
            let here = env
                .here
                .iter()
                .map(|path| format!(" {}", word(&format!(":(exclude,literal){path}"))))
                .collect::<String>();
            let missing = env
                .missing
                .iter()
                .map(|path| format!(" {}", word(&format!(":(literal){path}"))))
                .collect::<String>();
            // No `restore` of the disk names a `.env`, and `checkout-index`
            // writes only those missing when the command runs. The disk goes
            // first, while git still knows the files that `commit` lacks.
            // Where two names that differ in case are one file, `restore`
            // writes the new one and then deletes it as the old one: that
            // one is missing too.
            let any_env = word(":(exclude,glob)**/.env");
            let restore = |commit: &str, left: &str, unstaged: &str, by_name: &str| {
                let git = format!("git -C {repo}");
                let from = format!("{git} restore --source={commit}");
                let list = format!("{git} ls-files -z --deleted --");
                let write = format!("{git} checkout-index -z --stdin");
                let (staged, by_name) = if by_name.is_empty() {
                    (String::new(), String::new())
                } else {
                    // Listed apart: what `left` excludes is excluded even
                    // when it is also named. A second pipe and no `( )`,
                    // which fish does not take.
                    (
                        format!(" && {from} --staged --{by_name}"),
                        format!(" && {list}{by_name} | {write}"),
                    )
                };
                format!(
                    "{from} --worktree -- {folders}{left} {any_env} && {from} --staged -- {folders}{left}{unstaged}{staged} && {list} {folders}{left} | {write}{by_name}"
                )
            };
            // The commit of `ours` is off the branch, and the index with it.
            // `restore` takes away only the files the index lists.
            let listed = format!("git -C {repo} reset -q {ours} -- {folders}");
            let again = "If you changed any of these after this message, sync again first and use the new commands.";
            let deletes = if env.removed_here.is_empty() {
                ""
            } else {
                " It deletes the repository's `.env` of each skill this machine removed. If git refuses to, move your `.env` somewhere else and run the command again: do not force it."
            };
            failure = failure
                .fix(FixAction::unsafe_("skill.global.keep_theirs", format!("To keep the repository's version, run this and sync again. Yours stays only in this machine's repository, in `refs/ivar/global/unsent`. {again}")).command(format!("{listed} && {}", restore("origin/HEAD", &removed_there, &here, ""))))
                .fix(FixAction::unsafe_("skill.global.keep_ours", format!("To keep yours, do that first, then bring it back with this and sync once more.{deletes} {again}")).command(format!("{removed_here}{}", restore(ours, &kept, "", &missing))));
        } else {
            failure = failure.fix(FixAction::unsafe_("skill.global.merge_by_hand", format!("Merge `origin/HEAD` with git in `{}`, with `--allow-unrelated-histories` if git asks for it: ivar does not choose for a `.env`, or for a file outside `skills/`. Then sync again.", self.layout.repo())));
        }
        failure
    }
}

/// `name` as a glob that matches only itself.
fn glob_literal(name: &str) -> String {
    let mut glob = String::new();
    for character in name.chars() {
        if matches!(character, '*' | '?' | '[' | '\\') {
            glob.push('\\');
        }
        glob.push(character);
    }
    glob
}

pub(super) fn same_name(pairs: &[(Utf8PathBuf, Utf8PathBuf)], repo: &str) -> Failure {
    let names = pairs
        .iter()
        .map(|(first, second)| format!("`{first}` and `{second}`"))
        .collect::<Vec<_>>()
        .join("; ");
    Failure::blocked(
        "skill.global.same_name",
        format!("this disk cannot tell these names apart: {names}"),
    )
    .expected("names that differ by more than upper and lower case, or how an accent is written")
    .actual(UNTOUCHED)
    .fix(FixAction::unsafe_("skill.global.rename_one", format!("Rename all but one of each set of names: in `{repo}` when only this machine has it, otherwise in the repository. Then sync again.")))
}

/// How many files a refusal names before it only counts them.
const NAMED: usize = 10;

/// The first [`NAMED`] of `paths`, and how many more there are.
fn named(paths: &[&Utf8Path]) -> String {
    let mut names = paths
        .iter()
        .take(NAMED)
        .map(|path| format!("`{path}`"))
        .collect::<Vec<_>>()
        .join(", ");
    if paths.len() > NAMED {
        names = format!("{names} and {} more", paths.len() - NAMED);
    }
    names
}

pub(super) fn ignored_file(paths: &[&Utf8Path], repo: &str) -> Failure {
    let names = named(paths);
    Failure::blocked(
        "skill.global.ignored_file",
        format!("the repository now has files that git ignores on this machine: {names}"),
    )
    .expected("nothing of this machine alone in their place")
    .actual(UNTOUCHED)
    .fix(move_file(repo))
}

pub(super) fn unsent_file(paths: &[&Utf8Path], repo: &str) -> Failure {
    let names = named(paths);
    Failure::blocked(
        "skill.global.unsent_file",
        format!("the repository would replace or delete files that were never sent: {names}"),
    )
    .expected("nothing of this machine alone in their place")
    .actual(UNTOUCHED)
    .fix(move_file(repo))
}

fn move_file(repo: &str) -> FixAction {
    FixAction::unsafe_(
        "skill.global.move_file",
        format!(
            "In `{repo}`, move each one somewhere else to keep it, or delete it. Then sync again."
        ),
    )
}

pub(super) fn repository_in_the_way(folders: &[&Utf8Path], repo: &str) -> Failure {
    let names = named(folders);
    Failure::blocked(
        "skill.global.repository_in_the_way",
        format!("skills arrived where this machine has a git repository of its own: {names}"),
    )
    .expected("another name for one of the two")
    .actual(UNTOUCHED)
    .fix(FixAction::unsafe_(
        "skill.global.move_repository",
        format!(
            "In `{repo}`, rename the folder of each one, or move it somewhere else. Or give the skill another name in the repository. Then sync again."
        ),
    ))
}

pub(super) fn reincluded_file(paths: &[&Utf8Path], repo: &str) -> Failure {
    let names = named(paths);
    Failure::blocked(
        "skill.global.reincluded_file",
        format!("a `!` rule of a `.gitignore` would send what git ignores on this machine: {names}"),
    )
    .expected("no rule that brings back a file of this machine alone")
    .actual(UNTOUCHED)
    .fix(FixAction::unsafe_(
        "skill.global.move_reincluded",
        format!(
            "In `{repo}`, move each one out of that folder to keep it, or delete it. Or take the `!` rule out in the repository. Then sync again."
        ),
    ))
}

pub(super) fn not_a_folder() -> Failure {
    Failure::blocked(
        "skill.global.not_a_folder",
        "`skills` is not a folder in the repository",
    )
    .expected("a folder, or nothing")
    .actual(UNTOUCHED)
    .fix(FixAction::unsafe_(
        "skill.global.make_folder",
        "Make `skills` a folder in the repository, then sync again.",
    ))
}

pub(super) fn skills_path(files: &[Utf8PathBuf]) -> bool {
    files.iter().any(|path| path == "skills")
}

#[cfg(test)]
#[path = "../../../tests/unit/action/global/conflict.rs"]
mod tests;
