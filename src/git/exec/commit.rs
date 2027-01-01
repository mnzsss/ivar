use std::collections::{HashMap, HashSet};

use camino::{Utf8Path, Utf8PathBuf};

use crate::infra::{fs, proc};

use super::super::{CommitOutcome, Error, read};
use super::{git, respelled, run};

/// Pathspec magic that leaves every `.env` file out of a sweep, wherever it is.
///
/// A hall's `.gitignore` is what normally keeps a `.env` out of git, and a
/// hall whose `.gitignore` lost that line would otherwise have its secrets
/// swept into a commit and pushed by a command nobody is watching. Deliberately
/// not configurable: no automated commit wants a `.env`.
const NEVER_SWEPT: &str = ":(exclude,glob)**/.env";

/// Whether `path` names a file no automated commit may take.
fn never_swept(path: &Utf8Path) -> bool {
    path.file_name() == Some(".env")
}

/// `git commit --only -m <message> -- <paths>` — one commit holding the
/// changes to `paths` and nothing else the worktree has pending.
///
/// `git add <paths> && git commit` would be the obvious spelling and the wrong
/// one: the commit takes the whole index, so whatever the user had staged for
/// other paths would ride along under a message that does not describe it.
/// `--only` commits the named paths from the worktree and leaves the index
/// alone for everything else.
///
/// Which paths are *pending* is asked of `git status` with the paths as
/// pathspecs, and that one question settles three things at once: a new path
/// that `.gitignore` ignores is not listed (an explicit pathspec does not
/// override it), a path git has never seen and that no longer exists is not
/// listed (and `--only` would fail on it), and a directory is expanded to the
/// files in it. A path that was taken out of git is listed though it is now
/// ignored, which is one of the things [`settle_staged`] is for.
///
/// `--only` also refuses an untracked path, so those get an intent-to-add entry
/// first (`git add -N`), which records no content and stages nothing. If the
/// commit is refused, those entries are removed again.
///
/// [`settle_staged`] may make a commit before this one. When a later step
/// fails, the branch goes back to where it was, so that none is left.
///
/// `add`, `commit` and `reset` read the paths from their input: a folder of
/// thousands of files is more than a command line holds.
pub(crate) fn commit_paths(
    worktree: &Utf8Path,
    paths: &[Utf8PathBuf],
    message: &str,
) -> Result<CommitOutcome, Error> {
    commit_paths_as(worktree, paths, message, None)
}

/// [`commit_paths`], with each movement of the branch named `reflog` in its
/// reflog, which is written whatever the person's settings say.
pub(crate) fn commit_paths_as(
    worktree: &Utf8Path,
    paths: &[Utf8PathBuf],
    message: &str,
    reflog: Option<&str>,
) -> Result<CommitOutcome, Error> {
    if let Some(reason) = read::repo_state(worktree)?.skip_reason() {
        return Ok(CommitOutcome::Skipped(reason));
    }
    let inside: Vec<&Utf8PathBuf> = paths.iter().filter(|path| stays_inside(path)).collect();
    if inside.is_empty() {
        return Ok(CommitOutcome::Nothing);
    }
    let mut removal = None;
    let outcome = commit_pending(worktree, &inside, message, reflog, &mut removal);
    if outcome.is_err()
        && let Some(removal) = removal
    {
        // Only from the commit made here: a hook may have moved the branch.
        let mut command = git().cwd(worktree).arg("update-ref");
        if let Some(reflog) = reflog {
            command = command.arg("-m").arg(format!("{reflog}: removal undone"));
        }
        let _ = run(&command.args(["HEAD", &removal.before, &removal.made]));
    }
    outcome
}

/// The commit of removals [`settle_staged`] made, as object names.
struct Removal {
    before: String,
    made: String,
}

/// The steps of [`commit_paths`] that change the repository.
fn commit_pending(
    worktree: &Utf8Path,
    inside: &[&Utf8PathBuf],
    message: &str,
    reflog: Option<&str>,
    removal: &mut Option<Removal>,
) -> Result<CommitOutcome, Error> {
    let mut found = pending(worktree, inside)?;
    let replaced = if found.iter().any(|entry| entry.only_staged) {
        settle_staged(worktree, inside, message, reflog, &mut found, removal)?
    } else {
        Vec::new()
    };
    let pending = settle_kinds(worktree, &found)?;
    if pending.is_empty() {
        unindex(worktree, &replaced)?;
        return Ok(if removal.is_some() {
            CommitOutcome::Committed
        } else {
            CommitOutcome::Nothing
        });
    }
    let untracked: Vec<&Utf8Path> = pending
        .iter()
        .filter(|entry| entry.untracked)
        .map(|entry| entry.path.as_path())
        .collect();
    if !untracked.is_empty() {
        run(&on_paths(
            literal(worktree).arg("add").arg("--intent-to-add"),
            untracked.iter().copied(),
        ))?;
    }
    let committed = run(&on_paths(
        marked(literal(worktree), reflog)
            .arg("commit")
            .arg("--only")
            .arg("-m")
            .arg(message),
        pending.iter().map(|entry| entry.path.as_path()),
    ));
    if committed.is_err() && !untracked.is_empty() {
        let _ = run(&on_paths(
            literal(worktree).arg("reset").arg("--quiet"),
            untracked.iter().copied(),
        ));
    }
    committed?;
    // Last, so that a refused commit leaves the index as it was.
    unindex(worktree, &replaced)?;
    Ok(CommitOutcome::Committed)
}

/// `command`, before its subcommand, made to name `reflog` as what moves a ref.
pub(super) fn marked(command: proc::Command, reflog: Option<&str>) -> proc::Command {
    match reflog {
        Some(reflog) => command
            .env("GIT_REFLOG_ACTION", reflog)
            .args(["-c", "core.logAllRefUpdates=true"]),
        None => command,
    }
}

/// Takes `paths` out of the index, which `git status` would otherwise go on
/// listing as added once the last commit no longer has them.
fn unindex(worktree: &Utf8Path, paths: &[Utf8PathBuf]) -> Result<(), Error> {
    if !paths.is_empty() {
        run(&force_remove(
            git().cwd(worktree),
            paths.iter().map(Utf8PathBuf::as_path),
        ))?;
    }
    Ok(())
}

/// `command` as `git update-index --force-remove` of `paths`, read from its
/// input.
fn force_remove<'a>(
    command: proc::Command,
    paths: impl Iterator<Item = &'a Utf8Path>,
) -> proc::Command {
    let input = paths.map(|path| format!("{path}\0")).collect::<String>();
    command
        .args(["update-index", "--force-remove", "-z", "--stdin"])
        .stdin(input)
}

/// `git add -A` then `git commit -m <message>` — everything pending, staged or
/// not, new, modified or deleted, minus what `.gitignore` ignores and any
/// `.env` file ([`NEVER_SWEPT`]).
///
/// "Nothing pending" is decided after the add, from the index (`git diff
/// --cached --quiet`), so a change the user already staged counts and a tree
/// that only differs by ignored files does not.
pub(crate) fn commit_all(worktree: &Utf8Path, message: &str) -> Result<CommitOutcome, Error> {
    if let Some(reason) = read::repo_state(worktree)?.skip_reason() {
        return Ok(CommitOutcome::Skipped(reason));
    }
    run(&git()
        .cwd(worktree)
        .arg("add")
        .arg("-A")
        .arg("--")
        .arg(".")
        .arg(NEVER_SWEPT))?;
    if !staged_changes(worktree)? {
        return Ok(CommitOutcome::Nothing);
    }
    run(&git().cwd(worktree).arg("commit").arg("-m").arg(message))?;
    Ok(CommitOutcome::Committed)
}

/// `git diff --cached --quiet` — whether the index differs from `HEAD`.
///
/// Exit `1` is the answer "yes", not a failure; anything else non-zero is.
pub(crate) fn staged_changes(worktree: &Utf8Path) -> Result<bool, Error> {
    let command = git()
        .cwd(worktree)
        .arg("diff")
        .arg("--cached")
        .arg("--quiet");
    let output = crate::infra::proc::capture(&command)?;
    match output.code {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => Err(Error::refused(&command, output.diagnostic())),
    }
}

/// `git status --porcelain --untracked-files=no` — whether a tracked file
/// differs from the index, or the index from `HEAD`.
///
/// Untracked files are left out because they do not stop a rebase; tracked
/// changes do.
pub(crate) fn tracked_changes(worktree: &Utf8Path) -> Result<bool, Error> {
    let stdout = run(&git()
        .cwd(worktree)
        .arg("--no-optional-locks")
        .arg("status")
        .arg("--porcelain")
        .arg("--untracked-files=no"))?;
    Ok(!stdout.is_empty())
}

/// `git add -- <paths>`.
pub(crate) fn stage_paths(worktree: &Utf8Path, paths: &[Utf8PathBuf]) -> Result<(), Error> {
    if paths.is_empty() {
        return Ok(());
    }
    run(&literal(worktree)
        .arg("add")
        .arg("--")
        .args(paths.iter().map(|path| path.as_str())))?;
    Ok(())
}

/// A `git` invocation in `worktree` that reads every path as a literal one.
///
/// A path named by a caller is a file, not a pattern: without this a file
/// called `[draft].md` would be a glob and `:(top)x` would be magic.
fn literal(worktree: &Utf8Path) -> crate::infra::proc::Command {
    git().cwd(worktree).arg("--literal-pathspecs")
}

/// `command` with `paths` on its input, where no length limit applies.
fn on_paths<'a>(
    command: crate::infra::proc::Command,
    paths: impl Iterator<Item = &'a Utf8Path>,
) -> crate::infra::proc::Command {
    let input = paths.map(|path| format!("{path}\0")).collect::<String>();
    command
        .arg("--pathspec-from-file=-")
        .arg("--pathspec-file-nul")
        .stdin(input)
}

/// What `git commit --only` gets wrong: it reads the disk, so a change that is,
/// or may be, only in the index makes it send what left git, or fail with
/// `nothing to commit` on this and every later call. So the comparison is made
/// against the last commit instead, from an index of its own.
///
/// 1. What was taken out of git and is still on disk, ignored, is committed as
///    removed, from that index: `--only` would read the file back in.
///    So is a file that became a folder with nothing listed in it, such as one
///    that holds only ignored files: no other path would remove the old name,
///    and `--only` refuses it.
/// 2. What on disk equals the last commit has nothing to record, so the index
///    goes back to it. A new file staged with its content stays: somebody put
///    it there on purpose, and `git status` does not list it when ignored.
///
/// The removal comes first because a disk that does not separate case shows
/// `notes.md` as new only once the last commit no longer has `Notes.md`.
///
/// Leaves in `found` what is still to be committed, and in `removal` the commit
/// it made, if any: none when the last commit has nothing of what is to be
/// removed. Returns the files that became folders, which the caller has to take
/// out of the index too.
fn settle_staged(
    worktree: &Utf8Path,
    paths: &[&Utf8PathBuf],
    message: &str,
    reflog: Option<&str>,
    found: &mut Vec<Pending>,
    removal: &mut Option<Removal>,
) -> Result<Vec<Utf8PathBuf>, Error> {
    let folders = listed_folders(found);
    let mut replaced = Vec::new();
    for entry in found.iter() {
        if entry.gone
            && !folders.contains(entry.path.as_path())
            && fs::is_real_dir(&worktree.join(&entry.path))?
        {
            replaced.push(entry.path.clone());
        }
    }

    let stage = fs::TempDir::new()?;
    let index = stage.path().join("index");
    let apart = |command: proc::Command| command.env("GIT_INDEX_FILE", index.as_str());
    let head = git()
        .cwd(worktree)
        .args(["rev-parse", "--verify", "--quiet", "HEAD"]);
    let head = proc::capture(&head)?;
    let start = if head.success() { "HEAD" } else { "--empty" };
    run(&apart(git().cwd(worktree).arg("read-tree").arg(start)))?;

    // What cannot be inspected, such as a path through a file, is not there.
    let on_disk = |path: &Utf8Path| matches!(fs::entry_id(&worktree.join(path)), Ok(Some(_)));
    let (left, rest): (Vec<Pending>, Vec<Pending>) =
        std::mem::take(found).into_iter().partition(|entry| {
            replaced.contains(&entry.path)
                || entry.removed_from_index && !entry.also_untracked && on_disk(&entry.path)
        });
    if !left.is_empty() {
        run(&force_remove(
            apart(git().cwd(worktree)),
            left.iter().map(|entry| entry.path.as_path()),
        ))?;
        // A file that was only ever in the index leaves no change to commit.
        let changed = head.success() && {
            let after = run(&apart(git().cwd(worktree).arg("write-tree")))?;
            let before = run(&git().cwd(worktree).args(["rev-parse", "HEAD^{tree}"]))?;
            after.trim() != before.trim()
        };
        if changed {
            run(&marked(apart(git().cwd(worktree)), reflog)
                .arg("commit")
                .arg("-m")
                .arg(message))?;
            let made = run(&git().cwd(worktree).args(["rev-parse", "HEAD"]))?;
            *removal = Some(Removal {
                before: head.stdout.trim().to_owned(),
                made: made.trim().to_owned(),
            });
        }
    }

    let differs = records(&run(&apart(status(worktree, paths)))?)
        .into_iter()
        .map(|entry| entry.path)
        .collect::<HashSet<_>>();
    let (kept, same): (Vec<Pending>, Vec<Pending>) = rest
        .into_iter()
        .partition(|entry| entry.staged_new || differs.contains(&entry.path));
    if !same.is_empty() {
        run(&on_paths(
            literal(worktree).arg("reset").arg("--quiet"),
            same.iter().map(|entry| entry.path.as_path()),
        ))?;
    }
    *found = kept;
    Ok(replaced)
}

/// One path with something pending.
#[derive(Clone)]
struct Pending {
    path: Utf8PathBuf,
    /// Not known to git yet (`??`).
    untracked: bool,
    /// Git sees it as deleted (` D`, `D `, `AD` or `MD`; not an unmerged state).
    gone: bool,
    /// Something is, or may be, only in the index: any state but `??`, ` M`
    /// and ` T`. ` D` counts, as it is also how a file added with
    /// `--intent-to-add` and then deleted looks.
    only_staged: bool,
    /// Taken out of the index (`D `).
    removed_from_index: bool,
    /// A new file the index holds with its content (`A `, `AM` or `AT`).
    staged_new: bool,
    /// It has a `??` record besides its first one: nothing ignores it.
    also_untracked: bool,
}

/// Drops the paths that a change of kind makes impossible to hand to
/// `git commit --only`, which would refuse them (`does not have a commit
/// checked out`) and go on refusing every later commit with that path.
///
/// 1. A path git sees as deleted that is a real folder on disk with other
///    listed paths in it: committing those is what removes the old name. One
///    with none is for [`settle_staged`]. A submodule that moved shows as `M`,
///    so it stays.
/// 2. A path inside another listed path that is a file or a link on disk:
///    committing the outer one removes the ones inside. A folder that became
///    a link is how this happens, as git still lists the files it held.
///
/// The disk is asked, not git, because the index is exactly what is stale.
fn settle_kinds(worktree: &Utf8Path, found: &[Pending]) -> Result<Vec<Pending>, Error> {
    let listed: std::collections::HashSet<&Utf8Path> =
        found.iter().map(|entry| entry.path.as_path()).collect();
    let folders = listed_folders(found);
    let mut real_dirs: std::collections::HashMap<&Utf8Path, bool> =
        std::collections::HashMap::new();
    let mut kept = Vec::with_capacity(found.len());
    for entry in found {
        if entry.gone
            && folders.contains(entry.path.as_path())
            && fs::is_real_dir(&worktree.join(&entry.path))?
        {
            continue;
        }
        let mut inside_a_leaf = false;
        for outer in entry.path.ancestors().skip(1) {
            if !listed.contains(outer) {
                continue;
            }
            let real = match real_dirs.get(outer) {
                Some(real) => *real,
                None => {
                    let real = fs::is_real_dir(&worktree.join(outer))?;
                    real_dirs.insert(outer, real);
                    real
                }
            };
            if !real {
                inside_a_leaf = true;
                break;
            }
        }
        if !inside_a_leaf {
            kept.push(entry.clone());
        }
    }
    Ok(kept)
}

/// The folders that have a path of `found` in them. A repository inside the
/// worktree is listed as its folder with a `/` at the end, which counts as in
/// that folder.
fn listed_folders(found: &[Pending]) -> HashSet<&Utf8Path> {
    found
        .iter()
        .flat_map(|entry| {
            let itself = usize::from(!entry.path.as_str().ends_with('/'));
            entry.path.ancestors().skip(itself)
        })
        .collect()
}

/// The paths among `paths` that have something to commit. A new file that is
/// only another way to write a tracked name is not one: see [`respelled`].
fn pending(worktree: &Utf8Path, paths: &[&Utf8PathBuf]) -> Result<Vec<Pending>, Error> {
    let mut found = records(&run(&status(worktree, paths))?);
    let untracked = found
        .iter()
        .filter(|entry| entry.untracked)
        .map(|entry| entry.path.as_str())
        .collect::<Vec<_>>();
    let known = respelled(worktree, &untracked)?
        .into_iter()
        .map(Utf8PathBuf::from)
        .collect::<HashSet<_>>();
    found.retain(|entry| !(entry.untracked && known.contains(&entry.path)));
    Ok(found)
}

/// `git status --porcelain=v1 -z --untracked-files=all --no-renames` of
/// `paths`.
///
/// `-z` so that no path is quoted; `--no-renames` so that a move is a
/// deletion plus an addition, each of which `--only` can take as a path.
fn status(worktree: &Utf8Path, paths: &[&Utf8PathBuf]) -> proc::Command {
    literal(worktree)
        .arg("--no-optional-locks")
        .arg("status")
        .arg("--porcelain=v1")
        .arg("-z")
        .arg("--untracked-files=all")
        .arg("--no-renames")
        .arg("--")
        .args(paths.iter().map(|path| path.as_str()))
}

/// One entry for each path [`status`] names. Of a `.env` only its removal is
/// listed, which shows none of its text.
fn records(stdout: &str) -> Vec<Pending> {
    let mut found: Vec<Pending> = Vec::new();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for record in stdout.split('\0') {
        let (Some(columns), Some(path)) = (record.get(..2), record.get(3..)) else {
            continue;
        };
        let removal = matches!(columns, " D" | "D ");
        if path.is_empty() || (never_swept(Utf8Path::new(path)) && !removal) {
            continue;
        }
        let untracked = columns == "??";
        if let Some(first) = seen.get(path) {
            if let Some(entry) = found.get_mut(*first) {
                entry.also_untracked |= untracked;
            }
            continue;
        }
        seen.insert(path, found.len());
        found.push(Pending {
            path: Utf8PathBuf::from(path),
            untracked,
            gone: matches!(columns, " D" | "D " | "AD" | "MD"),
            only_staged: !matches!(columns, "??" | " M" | " T"),
            removed_from_index: columns == "D ",
            staged_new: matches!(columns, "A " | "AM" | "AT"),
            also_untracked: false,
        });
    }
    found
}

/// Whether `path` names something inside the worktree: relative, and never
/// stepping out of it. The commit helpers' own guarantee that no path outside
/// the worktree ever reaches a commit, whatever the caller passed.
fn stays_inside(path: &Utf8Path) -> bool {
    path.is_relative()
        && !path.as_str().is_empty()
        && path
            .components()
            .all(|part| !matches!(part, camino::Utf8Component::ParentDir))
}

#[cfg(test)]
#[path = "../../../tests/unit/git/commit.rs"]
mod tests;
