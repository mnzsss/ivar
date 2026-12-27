//! Syntax for stand-alone instruction file imports.

pub(crate) fn import_path(line: &str) -> Option<&str> {
    line.trim()
        .strip_prefix('@')
        .filter(|path| !path.is_empty() && !path.contains(char::is_whitespace))
}

/// Each `@import` of `text` with its line number. An `@` line in a fenced code
/// block is an example, so it imports nothing.
pub(crate) fn import_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut open: Option<(char, usize)> = None;
    text.lines().enumerate().filter_map(move |(index, line)| {
        if let Some((mark, len)) = open {
            let line = line.trim();
            if line.len() >= len && line.chars().all(|c| c == mark) {
                open = None;
            }
            return None;
        }
        open = opened_fence(line);
        if open.is_some() {
            return None;
        }
        import_path(line).map(|path| (index + 1, path))
    })
}

/// The mark and length of the code fence `line` opens, which may be on the
/// line of a list item.
pub(crate) fn opened_fence(line: &str) -> Option<(char, usize)> {
    let mut line = line.trim();
    while let Some((marker, rest)) = line.split_once(' ')
        && (matches!(marker, "-" | "*" | "+") || is_ordinal(marker))
    {
        line = rest.trim_start();
    }
    let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let info = line.trim_start_matches(mark);
    let count = line.len() - info.len();
    // A backtick after the opening run makes it inline code.
    (count >= 3 && !(mark == '`' && info.contains('`'))).then_some((mark, count))
}

/// Whether `marker` opens an ordered list item: `1.` or `1)`.
fn is_ordinal(marker: &str) -> bool {
    marker
        .strip_suffix(['.', ')'])
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}
