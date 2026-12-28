const SEARCH_PREFIXES: [&str; 5] = ["rtk proxy rg", "rtk rg", "rtk grep", "rg", "grep"];

pub(super) fn bash_search_command(command: &str) -> Option<String> {
    first_commands(command)
        .into_iter()
        .map(str::trim)
        .find(|segment| is_search(segment))
        .map(str::to_owned)
}

fn is_search(segment: &str) -> bool {
    SEARCH_PREFIXES.iter().any(|prefix| {
        segment.strip_prefix(prefix).is_some_and(|rest| {
            (rest.is_empty() || rest.starts_with(' ')) && !targets_only_non_code(rest)
        })
    })
}

/// Whether `command` runs `git grep` as the first command of a pipeline, with
/// or without git's own options before the verb (`git -C <dir> grep`) and an
/// `rtk` or `rtk proxy` wrapper.
pub(crate) fn runs_git_grep(command: &str) -> bool {
    first_commands(command).into_iter().any(|segment| {
        let mut words = segment.split_whitespace().peekable();
        if words.next_if_eq(&"rtk").is_some() {
            words.next_if_eq(&"proxy");
        }
        if words.next() != Some("git") {
            return false;
        }
        while let Some(word) = words.next() {
            match word {
                "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" => {
                    words.next();
                }
                option if option.starts_with('-') => {}
                verb => return verb == "grep",
            }
        }
        false
    })
}

/// Whether `command` asks the code graph through the CLI (`ivar graph …`).
pub(crate) fn runs_ivar_graph(command: &str) -> bool {
    command_segments(command)
        .into_iter()
        .any(|segment| segment.trim_start().starts_with("ivar graph "))
}

const NON_CODE_DIRS: [&str; 5] = ["dist", "build", "node_modules", "target", ".next"];
const NON_CODE_ROOTS: [&str; 4] = ["/tmp", "/private/tmp", "/var/folders", "/dev"];
const SCRATCH_DIR: &str = ".tmp";
const NON_CODE_EXTENSIONS: [&str; 4] = ["log", "txt", "out", "err"];

const VALUE_FLAGS: [&str; 14] = [
    "-g",
    "-t",
    "-T",
    "-e",
    "-f",
    "-A",
    "-B",
    "-C",
    "-m",
    "--glob",
    "--type",
    "--type-not",
    "--max-count",
    "--regexp",
];

fn targets_only_non_code(args: &str) -> bool {
    // A command `shlex` cannot read, such as one with an unclosed quote, is
    // split on whitespace.
    let words: Vec<&str> = if shlex::split(args).is_some() {
        quoted_words(args).collect()
    } else {
        args.split_whitespace().collect()
    };
    let mut words = words.into_iter();
    let mut positional = Vec::new();
    let mut pattern_from_flag = false;
    while let Some(word) = words.next() {
        // Read before the quotes go: `'>'` is a pattern, `>` a redirection.
        if let Some(file) = redirected_file(word) {
            if file.is_empty() {
                words.next();
            }
            continue;
        }
        let token = unquote(word);
        if VALUE_FLAGS.contains(&token.as_str()) {
            pattern_from_flag |= matches!(token.as_str(), "-e" | "-f" | "--regexp");
            words.next();
        } else if !token.starts_with('-') {
            positional.push(token);
        }
    }
    let targets = positional
        .get(usize::from(!pattern_from_flag)..)
        .unwrap_or_default();
    !targets.is_empty() && targets.iter().all(|t| is_non_code(t))
}

/// The words of `args`, split on blanks outside quotes, with the quotes kept.
fn quoted_words(args: &str) -> impl Iterator<Item = &str> {
    let (mut quote, mut escaped) = (None::<char>, false);
    args.split(move |c: char| {
        if escaped {
            escaped = false;
            return false;
        }
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some('"') | None, '\\') => escaped = true,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, _) => return c.is_ascii_whitespace(),
        }
        false
    })
    .filter(|word| !word.is_empty())
}

fn unquote(word: &str) -> String {
    shlex::split(word)
        .and_then(|parts| parts.into_iter().next())
        .unwrap_or_else(|| word.to_owned())
}

/// What follows the operator when `word` is a redirection (`>`, `2>/dev/null`,
/// `&>out`, `<in`). Empty when the file is the next word.
fn redirected_file(word: &str) -> Option<&str> {
    word.trim_start_matches(|c: char| c.is_ascii_digit() || c == '&')
        .strip_prefix(['<', '>'])
        .map(|rest| rest.trim_start_matches(['<', '>', '&']))
}

fn is_non_code(target: &str) -> bool {
    let path = camino::Utf8Path::new(target);
    let relative = path.strip_prefix("./").unwrap_or(path);
    NON_CODE_ROOTS.iter().any(|root| path.starts_with(root))
        || path.components().any(|c| c.as_str() == SCRATCH_DIR)
        || path
            .extension()
            .is_some_and(|ext| NON_CODE_EXTENSIONS.contains(&ext))
        || relative
            .components()
            .next()
            .is_some_and(|c| NON_CODE_DIRS.contains(&c.as_str()))
}

fn opens_heredoc(after_operator: &str) -> bool {
    after_operator
        .trim_start_matches('-')
        .trim_start()
        .starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '_' | '\'' | '"' | '\\'))
}

/// The first command of every pipeline in `command`, split on operators
/// outside quotes. Stops at the end of a line that opens a heredoc.
fn first_commands(command: &str) -> Vec<&str> {
    segments(command, false)
}

/// Every command in `command`, including the ones after a `|`, split on
/// operators outside quotes. Stops at the end of a line that opens a heredoc.
pub(crate) fn command_segments(command: &str) -> Vec<&str> {
    segments(command, true)
}

fn segments(command: &str, split_pipes: bool) -> Vec<&str> {
    let bytes = command.as_bytes();
    let (mut out, mut start, mut pipe_cut) = (Vec::new(), 0, None::<usize>);
    let (mut quote, mut escaped, mut heredoc) = (None::<u8>, false, false);
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        let prev = i.checked_sub(1).and_then(|p| bytes.get(p).copied());
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        match (quote, b) {
            (Some(q), _) if b == q => quote = None,
            (Some(b'"') | None, b'\\') => escaped = true,
            (Some(_), _) => {}
            (None, b'\'' | b'"') => quote = Some(b),
            (None, b'<') if command[i..].starts_with("<<<") => i += 2,
            (None, b'<') if command[i..].starts_with("<<") => {
                heredoc |= opens_heredoc(&command[i + 2..]);
                i += 1;
            }
            (None, b'#') if prev.is_none_or(|p| p.is_ascii_whitespace()) => {
                out.push(&command[start..pipe_cut.unwrap_or(i)]);
                let Some(newline) = command[i..].find('\n') else {
                    return out;
                };
                i += newline;
                start = i;
                pipe_cut = None;
                continue;
            }
            (None, b'&') if prev == Some(b'>') || bytes.get(i + 1) == Some(&b'>') => {}
            (None, b'|') if bytes.get(i + 1) == Some(&b'|') => {
                out.push(&command[start..pipe_cut.unwrap_or(i)]);
                i += 1;
                start = i + 1;
                pipe_cut = None;
            }
            (None, b'|') if split_pipes => {
                out.push(&command[start..i]);
                start = i + 1;
            }
            (None, b'|') => {
                pipe_cut.get_or_insert(i);
            }
            (None, b'&' | b';' | b'\n') => {
                out.push(&command[start..pipe_cut.unwrap_or(i)]);
                if b == b'\n' && heredoc {
                    return out;
                }
                if b == b'&' && bytes.get(i + 1) == Some(&b'&') {
                    i += 1;
                }
                start = i + 1;
                pipe_cut = None;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(&command[start..pipe_cut.unwrap_or(bytes.len())]);
    out
}
