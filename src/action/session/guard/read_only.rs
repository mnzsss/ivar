//! Which commands only read, for the shell check of default-branch checkouts.
//!
//! A command belongs here when it changes nothing by nature. One that depends
//! on what it is given is judged by its arguments, and one that runs another
//! command by that command. A loop or `$(...)` is not here on purpose: its
//! paths sit in a variable, where the check cannot see that an `rm` reaches
//! the checkout.

use camino::{Utf8Path, Utf8PathBuf};

/// Commands that only read, whatever their arguments.
#[rustfmt::skip]
const READ_ONLY: [&str; 37] = [
    "cd", "pwd", "ls", "cat", "head", "tail", "wc", "rg", "grep", "echo", "printf", "true", "test",
    "stat", "file", "tree", "which", "ivar", "sort", "uniq", "cut", "tr", "jq", "nl", "column",
    "basename", "dirname", "realpath", "readlink", "cmp", "diff", "comm", "md5sum", "sha1sum",
    "sha256sum", "od", "du",
];
/// `git` subcommands that only read.
#[rustfmt::skip]
const GIT_READ: [&str; 21] = [
    "log", "status", "diff", "show", "blame", "rev-parse", "ls-files", "ls-tree", "grep",
    "describe", "shortlog", "cat-file", "merge-base", "rev-list", "for-each-ref", "show-ref",
    "ls-remote", "check-ignore", "count-objects", "help", "version",
];
/// `cargo` subcommands that write only to the ignored `target/`.
const CARGO_READ: [&str; 6] = ["test", "check", "build", "clippy", "tree", "metadata"];
/// What `gh <noun> <verb>` only shows.
const GH_READ: [&str; 5] = ["list", "view", "status", "diff", "checks"];

/// Whether one simple command only reads.
pub(super) fn segment_reads(words: &[&str]) -> bool {
    let words: Vec<&str> = words
        .iter()
        .copied()
        .skip_while(|w| w.contains('=') && !w.starts_with('-'))
        .collect();
    let Some((command, args)) = words.split_first() else {
        return true;
    };
    // A script of the repository may ignore the flag and do its work, so only
    // a program found on the PATH gets this.
    if !command.contains('/') && matches!(args, ["--help" | "--version"]) {
        return true;
    }
    let program = command.rsplit('/').next().unwrap_or(command);
    match program {
        "git" => git_reads(args),
        "gh" => matches!(args, [_, verb, ..] if GH_READ.contains(verb) || *verb == "--help"),
        "cargo" => match args {
            [_, "--help"] => true,
            [sub, ..] => CARGO_READ.contains(sub) && !args.contains(&"--fix"),
            [] => false,
        },
        "sed" => args.contains(&"-n") && !args.iter().any(|a| a.starts_with("-i")),
        "find" => find_reads(args),
        "rtk" => segment_reads(args),
        other => READ_ONLY.contains(&other),
    }
}

/// `find` reads unless an action writes, and `-exec` is as good as the command
/// it runs.
fn find_reads(args: &[&str]) -> bool {
    if args
        .iter()
        .any(|a| matches!(*a, "-delete" | "-ok" | "-okdir" | "-fls") || a.starts_with("-fprint"))
    {
        return false;
    }
    args.split(|a| matches!(*a, "-exec" | "-execdir"))
        .skip(1)
        .all(|rest| {
            let end = rest.iter().position(|a| matches!(*a, ";" | "+"));
            let inner = rest.get(..end.unwrap_or(rest.len())).unwrap_or_default();
            !inner.is_empty() && segment_reads(inner)
        })
}

fn git_reads(args: &[&str]) -> bool {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match *arg {
            "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" => {
                args.next();
            }
            option if option.starts_with('-') => {}
            "branch" => {
                return args.all(|a| {
                    matches!(*a, "--show-current" | "-a" | "-r" | "--list" | "-v" | "-vv")
                });
            }
            "remote" => {
                let mut rest = args.skip_while(|a| matches!(**a, "-v" | "--verbose"));
                return match rest.next() {
                    None => true,
                    Some(sub) => matches!(*sub, "get-url" | "show"),
                };
            }
            "config" => return git_config_reads(args.as_slice()),
            "worktree" => return args.next() == Some(&"list"),
            "stash" => {
                return args
                    .next()
                    .is_some_and(|sub| matches!(*sub, "list" | "show"));
            }
            sub => return GIT_READ.contains(&sub),
        }
    }
    true
}

/// `git config <key>` prints the value; a second word would set it.
fn git_config_reads(args: &[&str]) -> bool {
    let asks = |a: &&str| matches!(*a, "--get" | "--get-all" | "--get-regexp" | "--list" | "-l");
    let says_where = |a: &&str| {
        matches!(
            *a,
            "--global" | "--system" | "--local" | "--worktree" | "--show-origin" | "--show-scope"
        )
    };
    let (options, names): (Vec<&str>, Vec<&str>) = args.iter().partition(|a| a.starts_with('-'));
    args.iter().any(asks)
        || matches!(names.first(), Some(&"get" | &"list"))
        || (names.len() == 1 && options.iter().all(says_where))
}

/// Clone options that take their value as the next word.
const CLONE_VALUE_OPTIONS: [&str; 20] = [
    "-b",
    "--branch",
    "-o",
    "--origin",
    "-u",
    "--upload-pack",
    "--reference",
    "--reference-if-able",
    "--depth",
    "--shallow-since",
    "--shallow-exclude",
    "-c",
    "--config",
    "--template",
    "-j",
    "--jobs",
    "--filter",
    "--server-option",
    "--bundle-uri",
    "--ref-format",
];
/// Clone options without a value.
const CLONE_FLAGS: [&str; 24] = [
    "--quiet",
    "--verbose",
    "--progress",
    "--no-checkout",
    "--bare",
    "--mirror",
    "--local",
    "--no-local",
    "--no-hardlinks",
    "--shared",
    "--recursive",
    "--recurse-submodules",
    "--shallow-submodules",
    "--no-shallow-submodules",
    "--single-branch",
    "--no-single-branch",
    "--no-tags",
    "--tags",
    "--reject-shallow",
    "--no-reject-shallow",
    "--sparse",
    "--remote-submodules",
    "--dissociate",
    "--also-filter-submodules",
];

/// The paths a `git [global options] clone ...` command writes, or `None` when
/// the command is not a clone or the analysis is not conclusive.
pub(super) fn clone_targets(words: &[&str], dir: &Utf8Path) -> Option<Vec<Utf8PathBuf>> {
    let mut words = words
        .iter()
        .copied()
        .skip_while(|w| w.contains('=') && !w.starts_with('-'));
    let program = words.next()?;
    if program.rsplit('/').next()? != "git" {
        return None;
    }
    let unresolvable = |w: &str| w.contains(['$', '~', '*', '?', '[', '{']);
    let mut base = dir.to_owned();
    loop {
        match words.next()? {
            "-C" => {
                let value = words.next()?;
                if unresolvable(value) {
                    return None;
                }
                base = base.join(value);
            }
            "-c" | "--git-dir" | "--work-tree" | "--namespace" => {
                words.next()?;
            }
            "clone" => break,
            option if option.starts_with('-') => {}
            _ => return None,
        }
    }
    let mut targets = Vec::new();
    let mut positional = Vec::new();
    while let Some(arg) = words.next() {
        if arg == "--" {
            positional.extend(words.by_ref());
        } else if arg == "--separate-git-dir" {
            targets.push(base.join(words.next()?));
        } else if let Some(value) = arg.strip_prefix("--separate-git-dir=") {
            targets.push(base.join(value));
        } else if CLONE_VALUE_OPTIONS.contains(&arg) {
            words.next()?;
        } else if let Some(letters) = arg.strip_prefix('-') {
            let bare = arg.split_once('=').map_or(arg, |(name, _)| name);
            let short_flags = !letters.is_empty()
                && !letters.starts_with('-')
                && letters.chars().all(|c| "qvnlsf46".contains(c));
            let long_value = arg.contains('=')
                && (CLONE_VALUE_OPTIONS.contains(&bare) || CLONE_FLAGS.contains(&bare));
            if !(short_flags || CLONE_FLAGS.contains(&arg) || long_value) {
                return None;
            }
        } else {
            positional.push(arg);
        }
    }
    if targets.iter().any(|t| unresolvable(t.as_str()))
        || positional.iter().any(|p| unresolvable(p))
    {
        return None;
    }
    match positional.as_slice() {
        [source] => {
            // The destination defaults to the source's name in the base directory.
            let name = source.trim_end_matches('/').rsplit(['/', ':']).next()?;
            targets.push(base.join(name.strip_suffix(".git").unwrap_or(name)));
            targets.push(base);
        }
        [_, destination] => targets.push(base.join(destination)),
        _ => return None,
    }
    Some(targets)
}
