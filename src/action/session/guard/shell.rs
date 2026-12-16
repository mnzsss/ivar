//! The shell check for default-branch checkouts.
//!
//! The path decision sees only file-edit tool calls. A subagent started at the
//! hall root (a T3 Code child, a provider with no kernel sandbox) can still
//! change `.ivar/repos/<repo>/<default>` through the shell. This check denies
//! a shell command when one of its simple commands reaches a default checkout,
//! through its cwd, a `cd` or `git -C` directory or a path argument, and is not
//! on a read-only allowlist. Like the rest of the guard it fails open: a hall or
//! manifest it cannot read allows.

use std::borrow::Cow;

use brush_parser::word::{self as shell_word, ParameterExpr, WordPiece, WordPieceWithSource};
use brush_parser::{ParserOptions, Token, TokenizerOptions, uncached_tokenize_str};
use camino::{Utf8Path, Utf8PathBuf};

use super::set::canonicalize_lenient;
use crate::domain::guard::ToolRequest;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

/// Commands that only read, whatever their arguments.
#[rustfmt::skip]
const READ_ONLY: [&str; 36] = [
    "cd", "pwd", "ls", "cat", "head", "tail", "wc", "rg", "grep", "echo", "printf", "true", "test",
    "stat", "file", "tree", "which", "ivar", "sort", "uniq", "cut", "tr", "jq", "nl", "column",
    "basename", "dirname", "realpath", "readlink", "cmp", "diff", "comm", "md5sum", "sha1sum",
    "sha256sum", "od",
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

    let tokens = uncached_tokenize_str(command, &TokenizerOptions::default()).ok()?;
    let mut dir = cwd.to_owned();
    for (segment, tokens) in segments(command, &tokens) {
        let mut words = Vec::new();
        let mut writes = false;
        let mut remaining = tokens;
        while let [token, rest @ ..] = remaining {
            let skip = harmless_redirect_len(remaining);
            if skip > 0 {
                remaining = remaining.get(skip..).unwrap_or_default();
                continue;
            }
            writes |= matches!(token, Token::Operator(op, _) if op.contains('>'));
            words.push(word(token));
            remaining = rest;
        }
        let substitutes = tokens
            .iter()
            .any(|token| matches!(token, Token::Word(raw, _) if contains_substitution(raw)));
        let words: Vec<_> = words.iter().map(Cow::as_ref).collect();
        if words.first() == Some(&"cd")
            && let Some(target) = words.get(1)
        {
            dir = dir.join(target);
        }
        // `git clone` only reads its source: judge it by where it writes.
        let clone_targets = if writes || substitutes {
            None
        } else {
            clone_targets(&words, &dir)
        };
        let repo = if let Some(targets) = clone_targets {
            targets
                .iter()
                .find_map(|target| checkout_of(target, &checkouts))
        } else {
            touched_checkout(&words, &dir, &checkouts).or_else(|| {
                // Substitutions are lexical words. Keep checking their raw text
                // for checkout paths without attempting to expand them.
                if !substitutes {
                    return None;
                }
                let raw_words: Vec<_> = segment
                    .split_whitespace()
                    .map(|word| word.trim_matches(['\'', '"']))
                    .collect();
                touched_checkout(&raw_words, &dir, &checkouts)
            })
        };
        let Some(repo) = repo else {
            continue;
        };
        if writes || substitutes || !segment_reads(&words) {
            return Some(format!(
                "this shell command can change `{repo}`'s default-branch checkout, which is read-only; \
                 run it in the feature's promoted worktree (`ivar feature promote {repo}`), \
                 or keep to read-only commands there"
            ));
        }
    }
    None
}

/// A short, factual warning when this shell call runs a destructive command
/// (`rm -rf`, `git push --force`, `git reset --hard`, `git clean -f`,
/// `git branch -D`, `git checkout -- .`, `git restore .`, `sudo`), or `None`.
/// It only informs: the call stays allowed. Quoted text is one word of its
/// command, so `echo "rm -rf /"` does not warn.
///
/// Best effort: git global options that take a separate value are skipped only
/// for `-C`, `-c`, `--git-dir`, `--work-tree` and `--namespace`, and `sudo`
/// options with a value (`sudo -u root rm -rf x`) end the look-through, so the
/// inner command is not inspected (`sudo` itself still warns).
pub(super) fn destructive_warning(req: &ToolRequest) -> Option<String> {
    if !matches!(req.tool.to_ascii_lowercase().as_str(), "bash" | "shell") {
        return None;
    }
    let command = req.input.get("command")?.as_str()?;
    let tokens = uncached_tokenize_str(command, &TokenizerOptions::default()).ok()?;
    let mut found: Vec<(&'static str, &'static str)> = Vec::new();
    for (_, tokens) in segments(command, &tokens) {
        let words: Vec<Cow<'_, str>> = tokens
            .iter()
            .filter(|token| matches!(token, Token::Word(..)))
            .map(word)
            .collect();
        let words: Vec<&str> = words.iter().map(Cow::as_ref).collect();
        let mut rest = words.as_slice();
        // Look through env assignments, `sudo` and `rtk` to the real command.
        while let [first, tail @ ..] = rest {
            let program = first.rsplit('/').next().unwrap_or(first);
            if is_env_assignment(first) {
                rest = tail;
            } else if program == "sudo" {
                let hit = ("sudo", "runs the command with elevated privileges");
                if !found.contains(&hit) {
                    found.push(hit);
                }
                rest = tail;
            } else if program == "rtk" {
                rest = tail;
            } else {
                break;
            }
        }
        if let Some(hit) = destructive_command(rest)
            && !found.contains(&hit)
        {
            found.push(hit);
        }
    }
    if found.is_empty() {
        return None;
    }
    let items: Vec<String> = found
        .iter()
        .map(|(name, effect)| format!("`{name}` {effect}"))
        .collect();
    Some(format!(
        "ivar: this shell call contains a destructive command: {}. The call was allowed.",
        items.join("; ")
    ))
}

/// `NAME=value` with `NAME` a shell identifier.
fn is_env_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

fn short_flag(arg: &str, letters: &[char]) -> bool {
    arg.strip_prefix('-')
        .is_some_and(|f| !f.starts_with('-') && f.chars().any(|c| letters.contains(&c)))
}

fn destructive_command(words: &[&str]) -> Option<(&'static str, &'static str)> {
    let (program, args) = words.split_first()?;
    let program = program.rsplit('/').next().unwrap_or(program);
    match program {
        "rm" => {
            let flag = |short: &[char], long: &str| {
                args.iter()
                    .take_while(|a| **a != "--")
                    .any(|a| *a == long || short_flag(a, short))
            };
            (flag(&['r', 'R'], "--recursive") && flag(&['f'], "--force")).then_some((
                "rm -rf",
                "deletes files and directories recursively without prompting",
            ))
        }
        "git" => {
            let mut iter = args.iter();
            let mut sub = None;
            while let Some(arg) = iter.next() {
                match *arg {
                    "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" => {
                        iter.next();
                    }
                    option if option.starts_with('-') => {}
                    other => {
                        sub = Some(other);
                        break;
                    }
                }
            }
            let rest: Vec<&str> = iter.copied().collect();
            match sub? {
                "push" => rest
                    .iter()
                    .any(|a| {
                        *a == "--force"
                            || a.starts_with("--force-with-lease")
                            || short_flag(a, &['f'])
                    })
                    .then_some(("git push --force", "overwrites remote history")),
                "reset" => rest
                    .contains(&"--hard")
                    .then_some(("git reset --hard", "discards uncommitted changes")),
                "clean" => (rest
                    .iter()
                    .any(|a| *a == "--force" || short_flag(a, &['f']))
                    && !rest
                        .iter()
                        .any(|a| *a == "--dry-run" || short_flag(a, &['n'])))
                .then_some(("git clean -f", "deletes untracked files")),
                "branch" => rest
                    .contains(&"-D")
                    .then_some(("git branch -D", "force-deletes a branch even if unmerged")),
                "checkout" => rest
                    .windows(2)
                    .any(|w| w == ["--", "."])
                    .then_some(("git checkout -- .", "discards unstaged changes in the tree")),
                "restore" => (rest.contains(&".")
                    && (!rest.contains(&"--staged") || rest.contains(&"--worktree")))
                .then_some(("git restore .", "discards changes in the tree")),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Pair each simple command's source text with its tokens.
fn segments<'a>(
    command: &'a str,
    tokens: &'a [Token],
) -> impl Iterator<Item = (&'a str, &'a [Token])> {
    // The lexer reports character offsets. String slicing needs byte offsets.
    let offsets: Vec<_> = command
        .char_indices()
        .map(|(offset, _)| offset)
        .chain(std::iter::once(command.len()))
        .collect();
    tokens
        .split(|token| {
            matches!(token, Token::Operator(op, _) if matches!(
                op.as_str(), "|" | "||" | "|&" | "&&" | "&" | ";" | ";;" | ";&" | ";;&" | "\n"
            ))
        })
        .filter_map(move |tokens| {
            let start = *offsets.get(tokens.first()?.location().start.index)?;
            let end = *offsets.get(tokens.last()?.location().end.index)?;
            Some((command.get(start..end)?, tokens))
        })
}

fn word(token: &Token) -> Cow<'_, str> {
    let raw = token.to_str();
    if let Token::Word(..) = token
        && let Some(words) = shlex::split(raw)
        && let Ok([literal]) = <[String; 1]>::try_from(words)
    {
        return literal.into();
    }
    // Keep shell constructs that shlex cannot express as one literal word.
    raw.into()
}

/// The repo whose default checkout this simple command reaches, run from `dir`.
fn touched_checkout(
    words: &[&str],
    dir: &Utf8Path,
    checkouts: &[(String, Utf8PathBuf)],
) -> Option<String> {
    let inside = |path: &Utf8Path| checkout_of(path, checkouts);
    inside(dir).or_else(|| {
        words
            .iter()
            .skip(1)
            .map(|word| word.trim_start_matches(['>', '<']))
            .filter(|word| word.contains('/') || word.starts_with('.'))
            .find_map(|word| inside(&dir.join(word)))
    })
}

/// The repo whose default checkout contains `path`.
fn checkout_of(path: &Utf8Path, checkouts: &[(String, Utf8PathBuf)]) -> Option<String> {
    let path = canonicalize_lenient(path);
    checkouts
        .iter()
        .find(|(_, checkout)| path.starts_with(checkout))
        .map(|(repo, _)| repo.clone())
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
fn clone_targets(words: &[&str], dir: &Utf8Path) -> Option<Vec<Utf8PathBuf>> {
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

/// Skip the allowlisted redirects only when the lexer sees redirect syntax.
fn harmless_redirect_len(tokens: &[Token]) -> usize {
    match tokens {
        [
            Token::Word(fd, fd_location),
            Token::Operator(op, op_location),
            Token::Word(target, _),
            ..,
        ] if fd == "2"
            && fd_location.end.index == op_location.start.index
            && matches!(
                (op.as_str(), target.as_str()),
                (">&", "1") | (">", "/dev/null")
            ) =>
        {
            3
        }
        [Token::Operator(op, _), Token::Word(target, _), ..]
            if matches!(op.as_str(), ">" | "&>") && target == "/dev/null" =>
        {
            2
        }
        _ => 0,
    }
}

fn contains_substitution(word: &str) -> bool {
    if !scan_substitution(word) {
        return false;
    }
    if !word.contains("${") {
        return true;
    }
    let Ok(pieces) = shell_word::parse(word, &ParserOptions::default()) else {
        return true;
    };
    let mut remaining = word.to_owned();
    mask_literal_removal_patterns(&pieces, 0, &mut remaining);
    scan_substitution(&remaining)
}

/// Bash gives prefix and suffix removal patterns their own quoting rules,
/// including when the surrounding parameter expansion is double-quoted.
fn mask_literal_removal_patterns(pieces: &[WordPieceWithSource], offset: usize, word: &mut String) {
    // Work backwards so shortening a pattern preserves earlier source offsets.
    for piece in pieces.iter().rev() {
        match &piece.piece {
            WordPiece::DoubleQuotedSequence(children)
            | WordPiece::GettextDoubleQuotedSequence(children) => {
                mask_literal_removal_patterns(children, offset, word);
            }
            WordPiece::ParameterExpansion(
                ParameterExpr::UseDefaultValues {
                    default_value: operand,
                    ..
                }
                | ParameterExpr::AssignDefaultValues {
                    default_value: operand,
                    ..
                }
                | ParameterExpr::IndicateErrorIfNullOrUnset {
                    error_message: operand,
                    ..
                }
                | ParameterExpr::UseAlternativeValue {
                    alternative_value: operand,
                    ..
                },
            ) => {
                // Reparse the operand to locate nested removal patterns. The
                // final scan still sees ordinary operand text in its outer quotes.
                if let Some(operand) = operand
                    && operand.contains("${")
                    && let Ok(children) = shell_word::parse(operand, &ParserOptions::default())
                {
                    let end = offset + piece.end_index - 1;
                    mask_literal_removal_patterns(&children, end - operand.len(), word);
                }
            }
            WordPiece::ParameterExpansion(
                ParameterExpr::RemoveSmallestPrefixPattern { pattern, .. }
                | ParameterExpr::RemoveLargestPrefixPattern { pattern, .. }
                | ParameterExpr::RemoveSmallestSuffixPattern { pattern, .. }
                | ParameterExpr::RemoveLargestSuffixPattern { pattern, .. },
            ) => {
                if let Some(pattern) = pattern
                    && !contains_substitution(pattern)
                {
                    let end = offset + piece.end_index - 1; // The closing brace.
                    word.replace_range(end - pattern.len()..end, " ");
                }
            }
            _ => {}
        }
    }
}

fn scan_substitution(word: &str) -> bool {
    let mut chars = word.chars().peekable();
    let mut quote = None;
    let mut ansi_c_quote = false;
    while let Some(ch) = chars.next() {
        match (quote, ch) {
            (Some('\''), '\\') if ansi_c_quote => {
                chars.next();
            }
            (Some('\''), '\'') | (Some('"'), '"') => quote = None,
            (Some('\''), _) => {}
            (_, '\\') => {
                chars.next();
            }
            (_, '`') => return true,
            (_, '$') if chars.peek() == Some(&'(') => return true,
            (None, '$') if chars.peek() == Some(&'\'') => {
                chars.next();
                quote = Some('\'');
                ansi_c_quote = true;
            }
            (None, '\'' | '"') => {
                quote = Some(ch);
                ansi_c_quote = false;
            }
            _ => {}
        }
    }
    false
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
            "config" => return args.any(|a| matches!(*a, "--get" | "--get-all" | "--list" | "-l")),
            sub => return GIT_READ.contains(&sub),
        }
    }
    true
}
