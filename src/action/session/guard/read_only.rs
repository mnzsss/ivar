//! Which commands only read, for the shell check of default-branch checkouts.
//!
//! A command belongs here when it changes nothing by nature. One that depends
//! on what it is given is judged by its arguments, and one that runs another
//! command by that command. A loop or `$(...)` is not here on purpose: its
//! paths sit in a variable, where the check cannot see that an `rm` reaches
//! the checkout.

use camino::{Utf8Path, Utf8PathBuf};

/// Commands that only read, whatever their arguments. `ivar` may write, but the
/// default checkouts are its to manage.
#[rustfmt::skip]
const READ_ONLY: [&str; 32] = [
    "cd", "pwd", "ls", "cat", "head", "tail", "wc", "grep", "echo", "printf", "true", "test",
    "stat", "which", "ivar", "cut", "tr", "jq", "nl", "column", "basename", "dirname", "realpath",
    "readlink", "cmp", "diff", "comm", "md5sum", "sha1sum", "sha256sum", "od", "du",
];
/// `git` subcommands that only read, unless they get `--output`.
#[rustfmt::skip]
const GIT_READ: [&str; 19] = [
    "log", "status", "diff", "show", "blame", "rev-parse", "ls-files", "ls-tree", "describe",
    "shortlog", "cat-file", "merge-base", "rev-list", "for-each-ref", "show-ref", "check-ignore",
    "count-objects", "help", "version",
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
    // the plain name of a program on the PATH gets this: not a path, and not a
    // `$VAR` or a `{}` that may stand for one.
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_.+".contains(c);
    if command.chars().all(plain) && matches!(args, ["--help" | "--version"]) {
        return true;
    }
    let Some(program) = program_name(command) else {
        return false;
    };
    match program {
        "sort" => !has_option(args, "o", &["output", "compress-program"], "kStT"),
        "uniq" => uniq_reads(args),
        "tree" => !has_option(args, "oR", &[], ""),
        "file" => !has_option(args, "C", &["compile"], "eFfmP"),
        "rg" => !has_option(args, "", &["pre", "hostname-bin"], "e"),
        "sed" => args.contains(&"-n") && !has_option(args, "iI", &["in-place"], "ef"),
        "git" => git_reads(args),
        "gh" => matches!(args, [_, verb, ..] if GH_READ.contains(verb) || *verb == "--help"),
        "cargo" => match args {
            [_, "--help"] => true,
            [sub, ..] => CARGO_READ.contains(sub) && !args.contains(&"--fix"),
            [] => false,
        },
        "find" => find_reads(args),
        "rtk" => segment_reads(args),
        other => READ_ONLY.contains(&other),
    }
}

/// The program `command` runs, or `None` for a path that may lead to a script
/// of a repository: a relative one, or one through `.ivar/`, where the default
/// checkouts and a session's links to them are.
fn program_name(command: &str) -> Option<&str> {
    let Some((_, name)) = command.rsplit_once('/') else {
        return Some(command);
    };
    let absolute = ["/", "~/", "$HOME/"]
        .iter()
        .any(|start| command.starts_with(start));
    (absolute && !command.contains("/.ivar/")).then_some(name)
}

/// Whether `args` holds an option that makes a reading command write a file or
/// run a program: a letter of `short`, alone or in a cluster, or a name of
/// `long`, which most programs also take cut short.
///
/// A letter of `valued` takes the rest of its cluster, or else the next word,
/// as its value, whatever that looks like.
fn has_option(args: &[&str], short: &str, long: &[&str], valued: &str) -> bool {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if *arg == "--" {
            return false;
        }
        if let Some(option) = arg.strip_prefix("--") {
            let name = option.split('=').next().unwrap_or(option);
            if long.iter().any(|full| full.starts_with(name)) {
                return true;
            }
        } else if let Some(cluster) = arg.strip_prefix('-') {
            let (letters, value) = match cluster.split_once(|c| valued.contains(c)) {
                Some((letters, value)) => (letters, Some(value)),
                None => (cluster, None),
            };
            if letters.contains(|c| short.contains(c)) {
                return true;
            }
            if value == Some("") {
                args.next();
            }
        }
    }
    false
}

/// `uniq` writes to the second file it is given.
fn uniq_reads(args: &[&str]) -> bool {
    let mut files = 0;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if *arg == "-" || !arg.starts_with('-') {
            files += 1;
        } else if !arg.starts_with("--") && arg.ends_with(['f', 's', 'w']) {
            // The number is the next word.
            args.next();
        }
    }
    files < 2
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
                return matches!(args.next(), Some(&("list" | "show")))
                    && !writes_output(args.as_slice());
            }
            "ls-remote" => {
                return !has_option(args.as_slice(), "", &["upload-pack", "exec"], "");
            }
            "grep" => {
                return !has_option(args.as_slice(), "O", &["open-files-in-pager"], "eABCfm");
            }
            sub => return GIT_READ.contains(&sub) && !writes_output(args.as_slice()),
        }
    }
    true
}

/// A `git` subcommand that shows a diff or a log writes it to the file
/// `--output` names. `-G` and `-S` take a text to look for.
fn writes_output(args: &[&str]) -> bool {
    has_option(args, "", &["output"], "GS")
}

/// `git config <key>` prints the value; a second word would set it. A key has
/// a `.` in it, which tells it from a subcommand such as `edit`.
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
        || (matches!(names.as_slice(), [key] if key.contains('.'))
            && options.iter().all(says_where))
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
    if program_name(words.next()?)? != "git" {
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
