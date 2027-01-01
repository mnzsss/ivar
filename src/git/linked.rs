//! Link only this directory to a remote; naming its git dir prevents a parent
//! repository from being mistaken for the global skills repository. Whoever
//! changes the repository holds the global skills write lock; `ivar skill
//! status -g` reads it without.

use std::{
    collections::{BTreeMap, HashSet},
    time::Duration,
};

use camino::{Utf8Path, Utf8PathBuf};

use crate::infra::{fs, github, hash, proc};

use super::{CommitOutcome, Error, PushOutcome, Upstream, exec};

const FIRST_BRANCH: &str = "main";
pub const REMOTE_HEAD: &str = "refs/remotes/origin/HEAD";
/// The last commit a sync took off the branch, with the earlier ones in its
/// reflog. [`push`] sends `HEAD` alone, so it never leaves this machine.
pub const UNSENT: &str = "refs/ivar/global/unsent";
/// What a sync names itself in the reflog of `HEAD`.
const MARK: &str = "ivar-sync";
const FETCH_DEADLINE: Duration = Duration::from_secs(600);

fn git_in(dir: &Utf8Path) -> proc::Command {
    exec::git()
        .arg("--git-dir")
        .arg(dir.join(".git").to_string())
        .cwd(dir)
}

/// Whether this exact folder has a `.git` entry, without asking a parent git.
///
/// # Errors
///
/// Returns [`Error`] if the filesystem cannot check the entry.
pub fn is_repository(dir: &Utf8Path) -> Result<bool, Error> {
    Ok(fs::exists(&dir.join(".git"))?)
}

/// The origin of this folder's repository, if it has one.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read this repository's config.
pub fn origin(dir: &Utf8Path) -> Result<Option<String>, Error> {
    if !is_repository(dir)? {
        return Ok(None);
    }
    let command = git_in(dir).args(["config", "--get", "remote.origin.url"]);
    let output = proc::capture(&command)?;
    match output.code {
        Some(0) => Ok(Some(output.stdout.trim().to_owned())),
        Some(1) => Ok(None),
        _ => Err(Error::refused(&command, output.diagnostic())),
    }
}

/// Every value of `remote.origin.url` in this folder's own config.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read this repository's config.
pub fn origin_urls(dir: &Utf8Path) -> Result<Vec<String>, Error> {
    let command = git_in(dir).args([
        "config",
        "--local",
        "--null",
        "--get-all",
        "remote.origin.url",
    ]);
    let output = proc::capture(&command)?;
    match output.code {
        Some(0) => Ok(output
            .stdout
            .split_terminator('\0')
            .map(|url| url.trim().to_owned())
            .collect()),
        Some(1) => Ok(Vec::new()),
        _ => Err(Error::refused(&command, output.diagnostic())),
    }
}

/// Make this exact folder a repository and set up its local exclusions/helper.
///
/// # Errors
///
/// Returns [`Error`] if git or the filesystem cannot complete a step.
pub fn link(dir: &Utf8Path, url: &str) -> Result<(), Error> {
    let command = git_in(dir).args(["init", "--quiet", "--initial-branch", FIRST_BRANCH]);
    exec::run(&command)?;
    exclude(dir, hash::LEFT_BY_PROGRAMS.map(str::to_owned))?;
    if github::is_github_https(url) {
        let check = git_in(dir).args(["config", "--local", "--get", "credential.helper"]);
        let output = proc::capture(&check)?;
        if output.code == Some(1) {
            exec::run(&git_in(dir).args([
                "config",
                "--local",
                "credential.helper",
                "!ivar git-credential",
            ]))?;
        } else if !output.success() {
            return Err(Error::refused(&check, output.diagnostic()));
        }
    }
    if origin(dir)?.is_none() {
        exec::run(&git_in(dir).args(["remote", "add", "origin", url]))?;
    }
    Ok(())
}

/// Add the lines that are missing to `.git/info/exclude`, the list of ignored
/// files that no commit carries.
fn exclude(dir: &Utf8Path, entries: impl IntoIterator<Item = String>) -> Result<(), Error> {
    let info = dir.join(".git/info");
    fs::ensure_dir(&info)?;
    let file = info.join("exclude");
    let mut text = fs::read_text(&file)?.unwrap_or_default();
    let mut known = text.lines().map(str::to_owned).collect::<HashSet<_>>();
    let new = entries
        .into_iter()
        .filter(|entry| known.insert(entry.clone()))
        .collect::<Vec<_>>();
    if new.is_empty() {
        return Ok(());
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    for entry in new {
        text.push_str(&entry);
        text.push('\n');
    }
    // Whole or not at all: a lost line would let its file be sent.
    fs::write_atomic(&file, text.as_bytes())?;
    Ok(())
}

/// What git ignores in `dir`, from its root. A folder is one path, ending in
/// `/`, only when a rule names it.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read the worktree.
pub fn ignored(dir: &Utf8Path) -> Result<Vec<String>, Error> {
    // `ls-files --ignored --directory` would also name a folder that only
    // holds ignored files, and that folder would then stay ignored for good.
    let output = exec::run(&git_in(dir).args([
        "--no-optional-locks",
        "status",
        "--porcelain=v1",
        "-z",
        "--ignored=matching",
        "--untracked-files=all",
    ]))?;
    let ignored = output
        .split('\0')
        .filter_map(|record| record.strip_prefix("!! "))
        .collect::<Vec<_>>();
    let known = exec::respelled(dir, &ignored)?;
    Ok(ignored
        .into_iter()
        .filter(|path| !known.contains(path))
        .map(str::to_owned)
        .collect())
}

/// The `.gitignore` files of `dir` that no commit carries, ignored ones too.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read the worktree.
pub fn untracked_rules(dir: &Utf8Path) -> Result<Vec<Utf8PathBuf>, Error> {
    let output = exec::run(&git_in(dir).args(["ls-files", "--others", "-z", "--", "*.gitignore"]))?;
    Ok(output
        .split('\0')
        .map(Utf8PathBuf::from)
        .filter(|path| path.file_name() == Some(".gitignore"))
        .collect())
}

/// What the rules of a worktree say of a list of paths.
#[derive(Debug, Default)]
pub struct Verdicts {
    /// Those a rule ignores.
    pub ignored: HashSet<String>,
    /// Those a `!` rule of a `.gitignore` brings back. No line of
    /// `.git/info/exclude` wins over such a rule.
    pub reincluded: HashSet<String>,
}

/// What the rules of `worktree` say of `paths`, whether they exist or not. A
/// path that ends in `/` is a folder: it has to exist in `worktree` for a rule
/// that only matches folders, such as `cache/`, to be seen.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read the rules.
pub fn check_rules(worktree: &Utf8Path, paths: &[String]) -> Result<Verdicts, Error> {
    // A folder is asked about without its `/`: with it, git 2.47 passes over a
    // `!` rule that names the folder, and answers for what is inside instead.
    let asked = paths
        .iter()
        .map(|path| (path.trim_end_matches('/'), path))
        .collect::<BTreeMap<_, _>>();
    // `./` keeps a name that starts with `:` from being read as pathspec magic.
    let input = asked
        .keys()
        .map(|path| format!("./{path}\0"))
        .collect::<String>();
    let command = exec::git()
        .cwd(worktree)
        .args(["check-ignore", "--verbose", "--no-index", "-z", "--stdin"])
        .stdin(input);
    let output = proc::capture(&command)?;
    if !matches!(output.code, Some(0 | 1)) {
        return Err(Error::refused(&command, output.diagnostic()));
    }
    let mut verdicts = Verdicts::default();
    // Source, line number, pattern and path of each path a rule matches.
    let mut fields = output.stdout.split('\0');
    while let (Some(source), Some(_), Some(pattern), Some(path)) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    {
        let Some(&path) = path.strip_prefix("./").and_then(|path| asked.get(path)) else {
            continue;
        };
        let source = Utf8Path::new(source);
        if !pattern.starts_with('!') {
            verdicts.ignored.insert(path.clone());
        // The files of the worktree are named from its root, the lists of the
        // user in full.
        } else if source.is_relative() && source.file_name() == Some(".gitignore") {
            verdicts.reincluded.insert(path.clone());
        }
    }
    Ok(verdicts)
}

/// Ignore these paths of `dir` on this machine, whatever its `.gitignore`
/// files stop naming.
///
/// # Errors
///
/// Returns [`Error`] if the list cannot be read or written.
pub fn go_on_ignoring<'a>(
    dir: &Utf8Path,
    paths: impl IntoIterator<Item = &'a str>,
) -> Result<(), Error> {
    exclude(dir, paths.into_iter().map(rule))
}

/// The line that ignores exactly `path`.
fn rule(path: &str) -> String {
    let mut line = String::from("/");
    for character in path.chars() {
        match character {
            // A rule is one line of text: these can only be matched by any.
            '\n' | '\r' | char::REPLACEMENT_CHARACTER => line.push('*'),
            '*' | '?' | '[' | '\\' | ' ' => line.extend(['\\', character]),
            _ => line.push(character),
        }
    }
    line
}

/// Fetch origin without touching checked-out files, branches, or the index.
///
/// # Errors
///
/// Returns [`Error`] if git cannot fetch or identify a remote branch.
pub fn fetch(dir: &Utf8Path) -> Result<(), Error> {
    let command = git_in(dir).args(["fetch", "--prune", "--quiet", "origin"]);
    exec::run_with_deadline(&command, FETCH_DEADLINE)?;
    if commit(dir, REMOTE_HEAD)?.is_some() {
        return Ok(());
    }
    let refs = exec::run(&git_in(dir).args([
        "for-each-ref",
        "--format=%(refname)",
        "refs/remotes/origin/",
    ]))?;
    let branches = refs
        .lines()
        .filter_map(|r| r.strip_prefix("refs/remotes/origin/"))
        .filter(|r| *r != "HEAD")
        .collect::<Vec<_>>();
    if branches.is_empty() {
        return Ok(());
    }
    let command = git_in(dir).args(["ls-remote", "--symref", "origin", "HEAD"]);
    let output = exec::run_with_deadline(&command, FETCH_DEADLINE)?;
    let default = output.lines().find_map(|line| {
        let (left, right) = line.split_once('\t')?;
        (right == "HEAD")
            .then(|| left.strip_prefix("ref: refs/heads/"))
            .flatten()
    });
    let selected = default
        .filter(|name| branches.contains(name))
        .or_else(|| branches.first().copied().filter(|_| branches.len() == 1))
        .or_else(|| branches.iter().copied().find(|name| *name == "main"));
    let Some(branch) = selected else {
        return Err(Error::refused(
            &command,
            format!("it has no default branch, only {}", branches.join(", ")),
        ));
    };
    exec::run(&git_in(dir).args([
        "symbolic-ref",
        REMOTE_HEAD,
        &format!("refs/remotes/origin/{branch}"),
    ]))?;
    Ok(())
}

/// Push the checked-out commit to the branch followed by `REMOTE_HEAD`.
///
/// # Errors
///
/// Returns [`Error`] if git cannot resolve the followed branch or push.
pub fn push(dir: &Utf8Path) -> Result<PushOutcome, Error> {
    let command = git_in(dir).args(["symbolic-ref", "--quiet", REMOTE_HEAD]);
    let output = proc::capture(&command)?;
    let branch = match output.code {
        Some(0) => output
            .stdout
            .trim()
            .strip_prefix("refs/remotes/origin/")
            .unwrap_or("main")
            .to_owned(),
        Some(1) => "main".to_owned(),
        _ => {
            return Err(Error::refused(&command, output.diagnostic()));
        }
    };
    let upstream = Upstream {
        remote: "origin".to_owned(),
        branch_ref: format!("refs/heads/{branch}"),
        name: format!("origin/{branch}"),
    };
    let result = exec::push_upstream(dir, &upstream)?;
    if result == PushOutcome::Pushed {
        exec::run(&git_in(dir).args([
            "symbolic-ref",
            REMOTE_HEAD,
            &format!("refs/remotes/origin/{branch}"),
        ]))?;
    }
    Ok(result)
}

fn query(command: &proc::Command) -> Result<Option<String>, Error> {
    let output = proc::capture(command)?;
    match output.code {
        Some(0) => Ok(Some(output.stdout.trim().to_owned())),
        Some(1) => Ok(None),
        _ => Err(Error::refused(command, output.diagnostic())),
    }
}

/// Resolve a revision to a commit id, or return `None` when it does not exist.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read the repository.
pub fn commit(dir: &Utf8Path, revision: &str) -> Result<Option<String>, Error> {
    query(&git_in(dir).args([
        "rev-parse",
        "--verify",
        "--quiet",
        &format!("{revision}^{{commit}}"),
    ]))
}

/// Whether any commit of `revision` changed `path`, which may be gone by now.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read the history of `revision`.
pub fn ever_tracked(dir: &Utf8Path, revision: &str, path: &str) -> Result<bool, Error> {
    let found = query(&git_in(dir).args([
        "rev-list",
        "-1",
        // Without it git skips a side of a merge that left no trace of `path`.
        "--full-history",
        revision,
        "--",
        // A folder may be named with what git reads as a pattern.
        &format!(":(literal){path}"),
    ]))?;
    Ok(found.is_some_and(|commit| !commit.is_empty()))
}

/// Find the latest commit shared by two histories.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read the repository.
pub fn common_ancestor(dir: &Utf8Path, a: &str, b: &str) -> Result<Option<String>, Error> {
    query(&git_in(dir).args(["merge-base", a, b]))
}

/// List direct child folders and their tree ids in a commit.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read the commit tree.
pub fn folders(
    dir: &Utf8Path,
    revision: &str,
    folder: &str,
) -> Result<BTreeMap<String, String>, Error> {
    folders_with(git_in(dir), revision, folder)
}

/// The same folder enumeration without replacement refs or lazy fetching.
pub(crate) fn offline_folders(
    dir: &Utf8Path,
    revision: &str,
    folder: &str,
) -> Result<BTreeMap<String, String>, Error> {
    folders_with(
        git_in(dir)
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_ALLOW_PROTOCOL", ""),
        revision,
        folder,
    )
}

fn folders_with(
    git: proc::Command,
    revision: &str,
    folder: &str,
) -> Result<BTreeMap<String, String>, Error> {
    let output = exec::run(&git.args([
        "ls-tree",
        "-z",
        "--full-tree",
        revision,
        &format!("{}/", folder.trim_end_matches('/')),
    ]))?;
    let mut result = BTreeMap::new();
    for entry in output.split('\0').filter(|entry| !entry.is_empty()) {
        let Some((metadata, path)) = entry.split_once('\t') else {
            continue;
        };
        let fields = metadata.split_whitespace().collect::<Vec<_>>();
        if fields.as_slice().first() == Some(&"040000")
            && fields.get(1) == Some(&"tree")
            && let Some(id) = fields.get(2)
        {
            result.insert(
                path.rsplit('/').next().unwrap_or(path).to_owned(),
                (*id).to_owned(),
            );
        }
    }
    Ok(result)
}

/// List every file, link, and submodule path in a commit.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read the tree or a path is not UTF-8.
pub fn files(dir: &Utf8Path, revision: &str) -> Result<Vec<Utf8PathBuf>, Error> {
    let output = exec::run(&git_in(dir).args([
        "ls-tree",
        "-r",
        "-z",
        "--name-only",
        "--full-tree",
        revision,
    ]))?;
    output
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(|path| {
            Utf8PathBuf::from_path_buf(path.into()).map_err(|path| Error::NotUtf8 {
                display: path.to_string_lossy().into_owned(),
            })
        })
        .collect()
}

/// The id of the file `path` holds in `revision`; `None` when it has no
/// file there.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read the commit tree.
pub fn blob(dir: &Utf8Path, revision: &str, path: &str) -> Result<Option<String>, Error> {
    let output = exec::run(&git_in(dir).args(["ls-tree", "-z", "--full-tree", revision, path]))?;
    Ok(output.split('\0').find_map(|entry| {
        let (metadata, _) = entry.split_once('\t')?;
        let mut fields = metadata.split_whitespace().skip(1);
        (fields.next() == Some("blob"))
            .then(|| fields.next().map(str::to_owned))
            .flatten()
    }))
}

/// Whether `path` is on disk as `revision` has it: no file changed, missing or
/// new. What git ignores, a new `.env` and the text of one, which no sync sends,
/// do not count; a `.env` of `revision` that is missing does. Neither the index of `dir` nor its objects are written.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read the commit or the worktree.
pub fn on_disk_as(dir: &Utf8Path, revision: &str, path: &str) -> Result<bool, Error> {
    let stage = fs::TempDir::new()?;
    let index = stage.path().join("index");
    let apart = || git_in(dir).env("GIT_INDEX_FILE", index.as_str());
    let all = ["--".to_owned(), format!(":(literal){path}")];
    let mut paths = all.to_vec();
    paths.push(":(exclude,glob)**/.env".to_owned());
    exec::run(&apart().args(["read-tree", revision]))?;
    // Without it every file counts as changed in an index just read.
    exec::run(&apart().args(["update-index", "-q", "--refresh"]))?;
    let changed = exec::run(
        &apart()
            .args(["diff-files", "--name-only"])
            .args(paths.clone()),
    )?;
    let missing = exec::run(&apart().args(["ls-files", "--deleted"]).args(all))?;
    let new = exec::run(
        &apart()
            .args(["ls-files", "--others", "--exclude-standard"])
            .args(paths),
    )?;
    Ok(changed.is_empty() && missing.is_empty() && new.is_empty())
}

/// Every path the index holds.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read the index.
pub fn indexed(dir: &Utf8Path) -> Result<HashSet<Utf8PathBuf>, Error> {
    let output = exec::run(&git_in(dir).args(["ls-files", "-z"]))?;
    Ok(output
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(Utf8PathBuf::from)
        .collect())
}

/// The files `to` has and `from` lacks, or has with other content. One that
/// only left is not among them.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read either tree.
pub fn brought(dir: &Utf8Path, from: &str, to: &str) -> Result<Vec<Utf8PathBuf>, Error> {
    let output = exec::run(&git_in(dir).args([
        "diff-tree",
        "-r",
        "-z",
        "--name-only",
        "--no-renames",
        "--diff-filter=d",
        from,
        to,
    ]))?;
    Ok(output
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(Utf8PathBuf::from)
        .collect())
}

/// The paths in which the index of `dir` and `revision` differ.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read the index or the commit.
pub fn unlike_index(dir: &Utf8Path, revision: &str) -> Result<HashSet<Utf8PathBuf>, Error> {
    let output = exec::run(&git_in(dir).args([
        "diff-index",
        "--cached",
        "-z",
        "--name-only",
        "--no-renames",
        revision,
    ]))?;
    Ok(output
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(Utf8PathBuf::from)
        .collect())
}

/// Check out `path` as `HEAD` has it. It goes on the input: on a Mac git
/// rewrites the accents of its arguments, which then name no file of `HEAD`.
///
/// # Errors
///
/// Returns [`Error`] if git cannot write the file.
pub fn restore(dir: &Utf8Path, path: &Utf8Path) -> Result<(), Error> {
    let command = git_in(dir)
        .args(["--literal-pathspecs", "checkout", "--quiet", "HEAD"])
        .args(["--pathspec-from-file=-", "--pathspec-file-nul"])
        .stdin(format!("{path}\0"));
    exec::run(&command)?;
    Ok(())
}

/// Commit in `worktree` the `paths` as `revision` has them. Nothing is done
/// without paths.
///
/// # Errors
///
/// Returns [`Error`] if git cannot check out or commit them.
pub fn take(
    worktree: &Utf8Path,
    revision: &str,
    paths: &[Utf8PathBuf],
    message: &str,
) -> Result<(), Error> {
    if paths.is_empty() {
        return Ok(());
    }
    exec::run(
        &exec::git()
            .cwd(worktree)
            .args(["--literal-pathspecs", "checkout", "--quiet", revision, "--"])
            .args(paths.iter().map(|path| path.as_str())),
    )?;
    exec::run(
        &exec::git()
            .cwd(worktree)
            .args(["commit", "--quiet", "-m", message]),
    )?;
    Ok(())
}

/// Merge a commit, preserving an in-progress merge for the caller on conflict.
/// No file is ever moved to follow a folder that was renamed: a renamed skill
/// is one that left and another that arrived.
///
/// # Errors
///
/// Returns [`Error`] if git cannot merge the commit.
pub fn merge(worktree: &Utf8Path, revision: &str, message: &str) -> Result<(), Error> {
    exec::run(&exec::git().cwd(worktree).args([
        "merge",
        // The default strategy of a git older than 2.50 ignores `no-renames`.
        // There this is another strategy; since 2.50 it is the same one.
        "--strategy",
        "recursive",
        "--no-ff",
        "--allow-unrelated-histories",
        "--strategy-option",
        "no-renames",
        "-m",
        message,
        revision,
    ]))?;
    Ok(())
}

/// Commit `paths` as a sync does: see [`exec::commit_paths_as`].
///
/// # Errors
///
/// Returns [`Error`] if git refuses the commit.
pub fn commit_paths(
    dir: &Utf8Path,
    paths: &[Utf8PathBuf],
    message: &str,
) -> Result<CommitOutcome, Error> {
    exec::commit_paths_as(dir, paths, message, Some(MARK))
}

/// Fast-forward the branch of `dir` to `revision`, as a sync does.
///
/// # Errors
///
/// Returns [`Error`] if git refuses to move.
pub fn fast_forward(dir: &Utf8Path, revision: &str) -> Result<(), Error> {
    exec::fast_forward_as(dir, revision, Some(MARK))
}

/// The reflog of `name`, one `format` line for each entry.
fn reflog(dir: &Utf8Path, format: &str, name: &str) -> proc::Command {
    git_in(dir)
        // With `log.showSignature` set, git writes what the verifier says
        // between the lines.
        .args(["log", "-g", "--no-show-signature"])
        .arg(format!("--format={format}"))
        .args([name, "--"])
}

/// The commits `HEAD` was moved to, newest first, each with whether a sync
/// moved it there. `HEAD` has to name a commit.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read the reflog.
pub fn head_moves(dir: &Utf8Path) -> Result<Vec<(String, bool)>, Error> {
    let output = exec::run(&reflog(dir, "%H%x09%gs", "HEAD"))?;
    let mark = format!("{MARK}:");
    Ok(output
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(commit, message)| (commit.to_owned(), message.starts_with(&mark)))
        .collect())
}

/// Move the branch of `HEAD` from `from` to `to`, or make it have no commit.
/// `None` as `from` asks for a branch with none yet. Files and index stay.
///
/// # Errors
///
/// Returns [`Error`] if the branch is not at `from` any more.
pub fn move_head(dir: &Utf8Path, to: Option<&str>, from: Option<&str>) -> Result<(), Error> {
    let command = git_in(dir).args(["-c", "core.logAllRefUpdates=true", "update-ref"]);
    let command = command.arg("-m").arg(format!("{MARK}: moved"));
    let command = match to {
        Some(to) => command.args(["HEAD", to, from.unwrap_or_default()]),
        None => command.args(["-d", "HEAD", from.unwrap_or_default()]),
    };
    exec::run(&command)?;
    Ok(())
}

/// Keep `commit` reachable in [`UNSENT`], after what was there.
///
/// # Errors
///
/// Returns [`Error`] if git cannot write the ref.
pub fn keep_unsent(dir: &Utf8Path, commit: &str) -> Result<(), Error> {
    exec::run(&git_in(dir).args(["update-ref", "--create-reflog", "-m", MARK, UNSENT, commit]))?;
    Ok(())
}

/// Every commit [`UNSENT`] has held, newest first.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read the reflog.
pub fn unsent(dir: &Utf8Path) -> Result<Vec<String>, Error> {
    if commit(dir, UNSENT)?.is_none() {
        return Ok(Vec::new());
    }
    let output = exec::run(&reflog(dir, "%H", UNSENT))?;
    Ok(output.lines().map(str::to_owned).collect())
}

/// A commit with the tree of `tree`, or an empty one, and these `parents`,
/// signed when the person signs theirs. No ref moves.
///
/// # Errors
///
/// Returns [`Error`] if git cannot write or sign it.
pub fn commit_tree(
    dir: &Utf8Path,
    tree: Option<&str>,
    parents: &[&str],
    message: &str,
) -> Result<String, Error> {
    let tree = match tree {
        Some(commit) => format!("{commit}^{{tree}}"),
        None => exec::run(&git_in(dir).arg("mktree").stdin(""))?
            .trim()
            .to_owned(),
    };
    let sign = query(&git_in(dir).args(["config", "--type=bool", "--get", "commit.gpgsign"]))?;
    let mut command = git_in(dir).arg("commit-tree").arg(tree);
    if sign.as_deref() == Some("true") {
        command = command.arg("-S");
    }
    for parent in parents {
        command = command.arg("-p").arg(*parent);
    }
    Ok(exec::run(&command.arg("-m").arg(message))?
        .trim()
        .to_owned())
}

/// The paths somebody staged: those in which the index differs from `HEAD`, or
/// all it holds before the first commit. An intent to add stages nothing.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read the index.
pub fn staged(dir: &Utf8Path) -> Result<HashSet<Utf8PathBuf>, Error> {
    if commit(dir, "HEAD")?.is_none() {
        return indexed(dir);
    }
    index_against_head(dir, &["--ita-invisible-in-index"])
}

/// The paths of the index that `HEAD` lacks or has with other content.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read the index or `HEAD`.
pub fn added_to_index(dir: &Utf8Path) -> Result<HashSet<Utf8PathBuf>, Error> {
    index_against_head(dir, &["--diff-filter=d"])
}

fn index_against_head(dir: &Utf8Path, options: &[&str]) -> Result<HashSet<Utf8PathBuf>, Error> {
    let output = exec::run(
        &git_in(dir)
            .args([
                "diff-index",
                "--cached",
                "-z",
                "--name-only",
                "--no-renames",
            ])
            .args(options.iter().copied())
            .arg("HEAD"),
    )?;
    Ok(output
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(Utf8PathBuf::from)
        .collect())
}

/// Put the index entries of `paths` back to what `HEAD` has.
///
/// # Errors
///
/// Returns [`Error`] if git cannot write the index.
pub fn unstage(dir: &Utf8Path, paths: &[&Utf8Path]) -> Result<(), Error> {
    // Without paths `git reset` means all of them.
    if paths.is_empty() {
        return Ok(());
    }
    let command = git_in(dir)
        .args(["--literal-pathspecs", "reset", "--quiet"])
        .args(["--pathspec-from-file=-", "--pathspec-file-nul"])
        .stdin(listed(paths));
    exec::run(&command)?;
    Ok(())
}

/// Take `paths` out of the index. Their files stay.
///
/// # Errors
///
/// Returns [`Error`] if git cannot write the index.
pub fn unindex(dir: &Utf8Path, paths: &[&Utf8Path]) -> Result<(), Error> {
    let command = git_in(dir)
        .args(["update-index", "--force-remove", "-z", "--stdin"])
        .stdin(listed(paths));
    exec::run(&command)?;
    Ok(())
}

/// Make the index hold for each of `paths` what the index file `from` holds,
/// nothing included.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read `from` or write the index.
pub fn restage(dir: &Utf8Path, from: &Utf8Path, paths: &[&Utf8Path]) -> Result<(), Error> {
    if paths.is_empty() {
        return Ok(());
    }
    let entries = exec::run(
        &git_in(dir)
            .env("GIT_INDEX_FILE", from.as_str())
            .args(["ls-files", "--stage", "-z"]),
    )?;
    let wanted = paths.iter().copied().collect::<HashSet<_>>();
    let entries = entries
        .split_terminator('\0')
        .filter(|entry| {
            entry
                .split_once('\t')
                .is_some_and(|(_, path)| wanted.contains(Utf8Path::new(path)))
        })
        .map(|entry| format!("{entry}\0"))
        .collect::<String>();
    unindex(dir, paths)?;
    exec::run(
        &git_in(dir)
            .args(["update-index", "-z", "--index-info"])
            .stdin(entries),
    )?;
    Ok(())
}

fn listed(paths: &[&Utf8Path]) -> String {
    paths.iter().map(|path| format!("{path}\0")).collect()
}

/// Finish the merge stopped in `worktree`: each of `removed` leaves, and then
/// each of `taken` is as `revision` has it.
///
/// # Errors
///
/// Returns [`Error`] if git cannot check out or commit them.
pub fn settle_with(
    worktree: &Utf8Path,
    revision: &str,
    removed: &[Utf8PathBuf],
    taken: &[&Utf8Path],
    message: &str,
) -> Result<(), Error> {
    let git = || exec::git().cwd(worktree).arg("--literal-pathspecs");
    exec::run(
        &git()
            // From the index alone, which is what is committed: on disk a
            // folder may stand where the file was.
            .args([
                "rm",
                "-r",
                "-f",
                "--cached",
                "--quiet",
                "--ignore-unmatch",
                "--",
            ])
            .args(removed.iter().map(|path| path.as_str())),
    )?;
    if !taken.is_empty() {
        exec::run(
            &git()
                .args(["checkout", "--quiet", revision, "--"])
                .args(taken.iter().map(|path| path.as_str())),
        )?;
    }
    exec::run(&git().args(["commit", "--quiet", "-m", message]))?;
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/unit/git/linked.rs"]
mod tests;
