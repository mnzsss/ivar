use std::collections::BTreeSet;

use camino::{Utf8Path, Utf8PathBuf};

use super::sync::skill_of;
use super::{Global, word};
use crate::error::{Failure, FixAction};

pub(super) const UNTOUCHED: &str =
    "nothing was received or sent, and the agents keep what they have";

impl Global {
    pub(super) fn conflict(&self, ours: &str, paths: &[Utf8PathBuf]) -> Failure {
        let ids = paths
            .iter()
            .filter_map(|path| skill_of(path))
            .collect::<BTreeSet<_>>();
        let others = paths
            .iter()
            .filter(|path| skill_of(path).is_none())
            .map(|path| path.as_str())
            .collect::<BTreeSet<_>>();
        let names = ids
            .iter()
            .chain(&others)
            .copied()
            .collect::<Vec<_>>()
            .join(", ");
        let folders = ids
            .iter()
            .map(|id| format!("skills/{}", word(id)))
            .collect::<Vec<_>>()
            .join(" ");
        let mut failure = Failure::blocked(
            "skill.global.conflict",
            format!("changed on this machine and in the repository: {names}"),
        )
        .expected("each skill changed on one side only since the last sync")
        .actual(UNTOUCHED);
        if others.is_empty() {
            let repo = word(self.layout.repo().as_str());
            failure = failure
                .fix(FixAction::unsafe_("skill.global.keep_theirs", "To keep the repository's version, run this and sync again. Yours stays in git's history.").command(format!("git -C {repo} --literal-pathspecs restore --source=origin/HEAD --staged --worktree -- {folders}")))
                .fix(FixAction::unsafe_("skill.global.keep_ours", "To keep yours, do that first, then bring it back with this and sync once more.").command(format!("git -C {repo} --literal-pathspecs restore --source={ours} --staged --worktree -- {folders}")));
        } else {
            failure = failure.fix(FixAction::unsafe_("skill.global.merge_by_hand", format!("Merge `origin/HEAD` with git in `{}`, with `--allow-unrelated-histories` if git asks for it: it is not only about skills. Then sync again.", self.layout.repo())));
        }
        failure
    }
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
    .expected("names that differ by more than upper and lower case")
    .actual(UNTOUCHED)
    .fix(FixAction::unsafe_("skill.global.rename_one", format!("Rename all but one of each set of names: in `{repo}` when only this machine has it, otherwise in the repository. Then sync again.")))
}

/// How many ignored files a refusal names before it only counts them.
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
    .fix(FixAction::unsafe_(
        "skill.global.move_file",
        format!(
            "In `{repo}`, move each one somewhere else to keep it, or delete it. Then sync again."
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
