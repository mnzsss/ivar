//! The shell check for default-branch checkouts.
//!
//! The path decision sees only file-edit tool calls. A subagent started at the
//! hall root (a T3 Code child, a provider with no kernel sandbox) can still
//! change `.ivar/repos/<repo>/<default>` through the shell. This check denies
//! a shell command when one of its simple commands reaches a default checkout,
//! through its cwd, a `cd` or `git -C` directory or a path argument, and is not
//! on a read-only allowlist. Like the rest of the guard it fails open: a hall or
//! manifest it cannot read allows.

use camino::{Utf8Path, Utf8PathBuf};

use super::set::canonicalize_lenient;
use crate::domain::guard::ToolRequest;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

/// Commands that only read, whatever their arguments.
const READ_ONLY: [&str; 29] = [
    "cd", "pwd", "ls", "cat", "head", "tail", "wc", "rg", "grep", "echo", "printf", "true", "test",
    "stat", "file", "tree", "which", "ivar", "sort", "uniq", "cut", "tr", "jq", "nl", "column",
    "basename", "dirname", "realpath", "readlink",
];
/// `git` subcommands that only read.
const GIT_READ: [&str; 13] = [
    "log",
    "status",
    "diff",
    "show",
    "blame",
    "rev-parse",
    "ls-files",
    "ls-tree",
    "grep",
    "describe",
    "shortlog",
    "cat-file",
    "merge-base",
];
/// `cargo` subcommands that write only to the ignored `target/`.
const CARGO_READ: [&str; 6] = ["test", "check", "build", "clippy", "tree", "metadata"];
/// Redirections that write nowhere a checkout can see.
const HARMLESS_REDIRECTS: [&str; 4] = ["2>&1", "2>/dev/null", "&>/dev/null", ">/dev/null"];

/// The denial reason when this shell call can change a default checkout, or
/// `None`. Only the parts of the command that reach a checkout must read.
pub(super) fn check(req: &ToolRequest, cwd: Option<&Utf8Path>) -> Option<String> {
    if !matches!(req.tool.to_ascii_lowercase().as_str(), "bash" | "shell") {
        return None;
    }
    let command = req.input.get("command")?.as_str()?;
    let cwd = cwd?;
    let layout = Layout::discover(cwd).ok()??;
    let manifest = Manifest::read(&layout).ok()??;
    let checkouts: Vec<(String, Utf8PathBuf)> = manifest
        .repos()
        .iter()
        .map(|repo| {
            let dir = layout.repo_worktree(repo.name(), repo.default_branch());
            (repo.name().as_str().to_owned(), canonicalize_lenient(&dir))
        })
        .collect();

    let mut command = command.to_owned();
    for redirect in HARMLESS_REDIRECTS {
        command = command.replace(redirect, " ");
    }
    let mut dir = cwd.to_owned();
    for segment in segments(&command) {
        let words = words(segment);
        if words.first() == Some(&"cd")
            && let Some(target) = words.get(1)
        {
            dir = dir.join(target);
        }
        let Some(repo) = touched_checkout(&words, &dir, &checkouts) else {
            continue;
        };
        if !segment_is_read_only(segment, &words) {
            return Some(format!(
                "this shell command can change `{repo}`'s default-branch checkout, which is read-only; \
                 run it in the feature's promoted worktree (`ivar feature promote {repo}`), \
                 or keep to read-only commands there"
            ));
        }
    }
    None
}

/// The command split into simple commands.
// ponytail: plain separator split, no real shell parser; a quoted path with
// spaces or a lone `&` slips through. Bring in a shell lexer if that bites.
fn segments(command: &str) -> impl Iterator<Item = &str> {
    command
        .split(['\n', ';', '|', '&'])
        .filter(|segment| !segment.trim().is_empty())
}

fn words(segment: &str) -> Vec<&str> {
    segment
        .split_whitespace()
        .map(|w| w.trim_matches(|c| c == '\'' || c == '"'))
        .filter(|w| !w.is_empty())
        .collect()
}

/// The repo whose default checkout this simple command reaches, run from `dir`.
fn touched_checkout(
    words: &[&str],
    dir: &Utf8Path,
    checkouts: &[(String, Utf8PathBuf)],
) -> Option<String> {
    let inside = |path: &Utf8Path| {
        let path = canonicalize_lenient(path);
        checkouts
            .iter()
            .find(|(_, checkout)| path.starts_with(checkout))
            .map(|(repo, _)| repo.clone())
    };
    inside(dir).or_else(|| {
        words
            .iter()
            .skip(1)
            .map(|word| word.trim_start_matches(['>', '<']))
            .filter(|word| word.contains('/') || word.starts_with('.'))
            .find_map(|word| inside(&dir.join(word)))
    })
}

/// Whether this simple command, with harmless redirects already removed, only
/// reads: no command substitution, no `>` and an allowlisted program.
fn segment_is_read_only(segment: &str, words: &[&str]) -> bool {
    !segment.contains("$(")
        && !segment.contains('`')
        && !segment.contains('>')
        && segment_reads(words)
}

fn segment_reads(words: &[&str]) -> bool {
    let words: Vec<&str> = words
        .iter()
        .copied()
        .skip_while(|w| w.contains('=') && !w.starts_with('-'))
        .collect();
    let Some((program, args)) = words.split_first() else {
        return true;
    };
    let program = program.rsplit('/').next().unwrap_or(program);
    match program {
        "git" => git_reads(args),
        "cargo" => args
            .first()
            .is_some_and(|sub| CARGO_READ.contains(sub) && !args.contains(&"--fix")),
        "sed" => args.contains(&"-n") && !args.iter().any(|a| a.starts_with("-i")),
        "find" => !args.iter().any(|a| {
            matches!(
                *a,
                "-delete" | "-exec" | "-execdir" | "-ok" | "-okdir" | "-fprint"
            )
        }),
        "rtk" => segment_reads(args),
        other => READ_ONLY.contains(&other),
    }
}

fn git_reads(args: &[&str]) -> bool {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match *arg {
            "-C" | "-c" => {
                args.next();
            }
            option if option.starts_with('-') => {}
            "branch" => {
                return args.all(|a| {
                    matches!(*a, "--show-current" | "-a" | "-r" | "--list" | "-v" | "-vv")
                });
            }
            "config" => return args.any(|a| matches!(*a, "--get" | "--get-all" | "--list" | "-l")),
            sub => return GIT_READ.contains(&sub),
        }
    }
    true
}
