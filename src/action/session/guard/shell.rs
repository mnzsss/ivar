//! The shell check for default-branch checkouts.
//!
//! The path decision sees only file-edit tool calls. A subagent started at the
//! hall root (a T3 Code child, a provider with no kernel sandbox) can still
//! change `.ivar/repos/<repo>/<default>` through the shell. This check denies
//! a shell command when one of its simple commands reaches a default checkout,
//! through its cwd, a `cd` or `git -C` directory, the path of its program or a
//! path argument, and is not on a read-only allowlist. Like the rest of the
//! guard it fails open: a hall or manifest it cannot read allows.

use std::borrow::Cow;

use brush_parser::word::{self as shell_word, ParameterExpr, WordPiece, WordPieceWithSource};
use brush_parser::{ParserOptions, Token, TokenizerOptions, uncached_tokenize_str};
use camino::{Utf8Path, Utf8PathBuf};

mod destructive;

pub(in crate::action::session::guard) use destructive::destructive_warning;

use super::read_only::{clone_targets, segment_reads};
use super::set::canonicalize_lenient;
use crate::domain::guard::ToolRequest;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

/// The denial reason when this shell call can change a default checkout, or
/// `None`. Only the parts of the command that reach a checkout must read.
///
/// `home` stands in for a leading `~`, `$HOME` or `${HOME}` of a word, which
/// the shell would expand before running the command. Without it nothing is
/// replaced.
pub(super) fn check(
    req: &ToolRequest,
    cwd: Option<&Utf8Path>,
    home: Option<&Utf8Path>,
) -> Option<String> {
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
            words.push(expand_home(word(token), home));
            remaining = rest;
        }
        let substitutes = tokens
            .iter()
            .any(|token| matches!(token, Token::Word(raw, _) if contains_substitution(raw)));
        let words: Vec<_> = words.iter().map(Cow::as_ref).collect();
        if words.first() == Some(&"cd")
            && let Some(target) = cd_target(words.get(1..).unwrap_or_default())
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
            touched_checkout(&words, &dir, &checkouts, home).or_else(|| {
                // Substitutions are lexical words. Keep checking their raw text
                // for checkout paths without attempting to expand them.
                if !substitutes {
                    return None;
                }
                let raw_words = raw_candidates(segment, home);
                let raw_words: Vec<_> = raw_words.iter().map(String::as_str).collect();
                touched_checkout(&raw_words, &dir, &checkouts, home)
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

/// The directory a `cd` with these arguments goes to. Options come first and
/// `--` ends them, so the word after it is the target whatever it starts with.
/// A lone `-` means the previous directory, which is not known here.
fn cd_target<'a>(args: &[&'a str]) -> Option<&'a str> {
    let mut args = args.iter().copied();
    loop {
        match args.next()? {
            "--" => return args.next(),
            "-" => return None,
            arg if arg.starts_with('-') => {}
            arg => return Some(arg),
        }
    }
}

/// `NAME=value` with `NAME` a shell identifier.
fn is_env_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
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

/// `word` with a leading `~`, `$HOME` or `${HOME}` replaced by `home`, when it
/// is the whole word or is followed by `/`. The guard no longer knows which
/// quotes the word had, so it expands in doubt: a folder literally named `~`
/// is refused at worst, while skipping would let a checkout change.
fn expand_home<'a>(word: Cow<'a, str>, home: Option<&Utf8Path>) -> Cow<'a, str> {
    let Some(home) = home else {
        return word;
    };
    let rest = ["~", "${HOME}", "$HOME"]
        .iter()
        .find_map(|prefix| word.strip_prefix(prefix))
        .filter(|rest| rest.is_empty() || rest.starts_with('/'));
    match rest {
        Some(rest) => format!("{}{rest}", home.as_str().trim_end_matches('/')).into(),
        None => word,
    }
}

/// The words of a segment that holds a substitution, read from its raw text.
/// Each is compared whole and by every fragment between `(` and backticks.
fn raw_candidates(segment: &str, home: Option<&Utf8Path>) -> Vec<String> {
    let mut candidates = Vec::new();
    for raw in segment.split_whitespace() {
        let raw: String = raw.chars().filter(|c| !matches!(c, '\'' | '"')).collect();
        let raw = raw.trim_end_matches([')', '`']);
        for form in std::iter::once(raw).chain(raw.split(['(', '`'])) {
            let form = form
                .trim_start_matches(['>', '<'])
                .trim_end_matches([')', '`']);
            candidates.push(expand_home(form.into(), home).into_owned());
        }
    }
    candidates
}

/// The repo whose default checkout this simple command reaches, run from `dir`.
fn touched_checkout(
    words: &[&str],
    dir: &Utf8Path,
    checkouts: &[(String, Utf8PathBuf)],
    home: Option<&Utf8Path>,
) -> Option<String> {
    let inside = |path: &Utf8Path| checkout_of(path, checkouts);
    let names = |word: &str| {
        (word.contains('/') || word.starts_with('.')).then(|| inside(&dir.join(word)))?
    };
    // Variables that only keep a value do not reach the path it holds.
    let keeps = || {
        words
            .iter()
            .find(|w| !is_env_assignment(w))
            .is_some_and(|program| {
                ["export", "local", "declare", "typeset", "readonly", "alias"].contains(program)
            })
    };
    inside(dir).or_else(|| {
        words.iter().find_map(|word| {
            let word = word.trim_start_matches(['>', '<']);
            names(word).or_else(|| {
                // A heredoc body is one word of many lines: not a value.
                let (name, value) = word.split_once('=').filter(|_| !word.contains('\n'))?;
                let counts = name.starts_with('-') || (is_env_assignment(word) && !keeps());
                counts
                    .then(|| names(&expand_home(value.into(), home)))
                    .flatten()
            })
        })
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
