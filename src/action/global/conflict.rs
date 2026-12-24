use std::collections::BTreeSet;

use camino::Utf8PathBuf;

use crate::error::{Failure, FixAction};
use crate::infra::fs;

use super::{Global, word};

impl Global {
    pub(super) fn conflict(&self, ours: &str, paths: &[Utf8PathBuf]) -> Failure {
        let names = paths
            .iter()
            .map(|path| path.strip_prefix("skills").unwrap_or(path).to_string())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(", ");
        let folders = paths
            .iter()
            .filter_map(|path| {
                path.strip_prefix("skills")
                    .ok()?
                    .components()
                    .next()
                    .map(|part| format!("skills/{}", word(part.as_str())))
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(" ");
        let mut failure = Failure::blocked(
            "skill.global.conflict",
            format!("changed on this machine and in the repository: {names}"),
        )
        .expected("each skill changed on one side only since the last sync")
        .actual("nothing was received or sent, and the agents keep what they have");
        if paths.iter().all(|path| path.starts_with("skills/")) {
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

pub(super) fn same_name(pair: &(Utf8PathBuf, Utf8PathBuf), repo: &str) -> Failure {
    let mut failure = Failure::blocked(
        "skill.global.same_name",
        format!(
            "this disk cannot tell these names apart: `{}` and `{}`",
            pair.0, pair.1
        ),
    )
    .expected("names that differ by more than upper and lower case")
    .actual("nothing was received or sent, and the agents keep what they have");
    failure = failure.fix(FixAction::unsafe_("skill.global.rename_one", format!("Rename one of the two: in `{repo}` when only this machine has it, otherwise in the repository. Then sync again.")));
    failure
}

pub(super) fn not_a_folder(repo: &str) -> Failure {
    Failure::blocked(
        "skill.global.not_a_folder",
        "`skills` is not a folder in the repository",
    )
    .expected("a folder, or nothing")
    .actual("nothing was received or sent, and the agents keep what they have")
    .fix(FixAction::unsafe_(
        "skill.global.make_folder",
        format!("Make `skills` a folder in `{repo}`, then sync again."),
    ))
}

pub(super) fn skills_path(files: &[Utf8PathBuf]) -> bool {
    files.iter().any(|path| path == "skills")
}

pub(super) fn own_repository(path: &Utf8PathBuf, files: &[Utf8PathBuf]) -> bool {
    fs::is_real_dir(path).unwrap_or(false)
        && fs::exists(&path.join(".git")).unwrap_or(false)
        && !files.iter().any(|file| file.starts_with(path))
}
