//! The shell check for default-branch checkouts.
//!
//! The path decision sees only file-edit tool calls. A subagent started at the
//! hall root (a T3 Code child, a provider with no kernel sandbox) can still
//! change `.ivar/repos/<repo>/<default>` through the shell. This check denies
//! a shell command that reaches a default checkout, through its cwd, a `cd` or
//! `git -C` directory or a path argument, unless every command in it is on a
//! read-only allowlist. Like the rest of the guard it fails open: a hall or
//! manifest it cannot read allows.

use camino::{Utf8Path, Utf8PathBuf};

use super::set::canonicalize_lenient;
use crate::domain::guard::ToolRequest;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

/// Commands that only read, whatever their arguments.
const READ_ONLY: [&str; 18] = [
    "cd", "pwd", "ls", "cat", "head", "tail", "wc", "rg", "grep", "echo", "printf", "true", "test",
    "stat", "file", "tree", "which", "ivar",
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
/// `None`.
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

    let segments = segments(command);
    let repo = touched_checkout(&segments, cwd, &checkouts)?;
    if is_read_only(command, &segments) {
        return None;
    }
    Some(format!(
        "this shell command can change `{repo}`'s default-branch checkout, which is read-only; \
         run it in the feature's promoted worktree (`ivar feature promote {repo}`), \
         or keep to read-only commands there"
    ))
}

/// The command split into simple commands, each as its words.
// ponytail: whitespace split with quote trimming, no real shell parser; a quoted
// path with spaces or a lone `&` slips through. Bring in a shell lexer if that bites.
fn segments(command: &str) -> Vec<Vec<String>> {
    let mut text = command.to_owned();
    for separator in ["&&", "||", ";", "|"] {
        text = text.replace(separator, "\n");
    }
    text.lines()
        .map(|line| {
            line.split_whitespace()
                .map(|w| w.trim_matches(|c| c == '\'' || c == '"').to_owned())
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>()
        })
        .filter(|words| !words.is_empty())
        .collect()
}

/// The repo whose default checkout one of the segments reaches.
fn touched_checkout(
    segments: &[Vec<String>],
    cwd: &Utf8Path,
    checkouts: &[(String, Utf8PathBuf)],
) -> Option<String> {
    let inside = |path: &Utf8Path| {
        let path = canonicalize_lenient(path);
        checkouts
            .iter()
            .find(|(_, dir)| path.starts_with(dir))
            .map(|(repo, _)| repo.clone())
    };
    let mut dir = cwd.to_owned();
    if let Some(repo) = inside(&dir) {
        return Some(repo);
    }
    for words in segments {
        if words.first().is_some_and(|w| w == "cd")
            && let Some(target) = words.get(1)
        {
            dir = dir.join(target);
        }
        for word in words.iter().skip(1) {
            if word.contains('/') || word.starts_with('.') {
                let word = word.trim_start_matches(['>', '<']);
                if let Some(repo) = inside(&dir.join(word)) {
                    return Some(repo);
                }
            }
        }
        if let Some(repo) = inside(&dir) {
            return Some(repo);
        }
    }
    None
}

fn is_read_only(command: &str, segments: &[Vec<String>]) -> bool {
    if command.contains("$(") || command.contains('`') {
        return false;
    }
    let mut rest = command.to_owned();
    for redirect in HARMLESS_REDIRECTS {
        rest = rest.replace(redirect, "");
    }
    if rest.contains('>') {
        return false;
    }
    segments.iter().all(|words| {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        segment_reads(&words)
    })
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
