//! The sections of a Markdown file, told from its text alone.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// An ATX heading and the lines of its section, 1-indexed and inclusive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Heading {
    pub level: usize,
    pub title: String,
    pub start_line: usize,
    pub end_line: usize,
}

/// Whether `path` names a `.md` or `.mdx` file, in any letter case.
#[must_use]
pub fn is_markdown(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, extension)| {
        extension.eq_ignore_ascii_case("md") || extension.eq_ignore_ascii_case("mdx")
    })
}

/// The headings of `text` in order. A section ends before the next heading of
/// the same or a higher level, or at the last line.
///
/// Only `#` headings count: not one inside a code fence or the frontmatter, not
/// one without a title, and not the `===` or `---` underlined form.
#[must_use]
pub fn headings(text: &str) -> Vec<Heading> {
    let lines: Vec<&str> = text.lines().collect();
    let mut found: Vec<Heading> = Vec::new();
    // Indexes into `found` of the sections still running, outermost first.
    let mut open: Vec<usize> = Vec::new();
    let mut fence: Option<Fence> = None;
    for (index, line) in lines.iter().enumerate().skip(frontmatter_len(&lines)) {
        if let Some(current) = &fence {
            if current.is_closed_by(line) {
                fence = None;
            }
            continue;
        }
        fence = Fence::opened_by(line);
        if fence.is_some() {
            continue;
        }
        let Some((level, title)) = atx_heading(line) else {
            continue;
        };
        while let Some(&last) = open.last() {
            let Some(section) = found.get_mut(last).filter(|s| s.level >= level) else {
                break;
            };
            section.end_line = index;
            open.pop();
        }
        open.push(found.len());
        found.push(Heading {
            level,
            title: title.to_owned(),
            start_line: index + 1,
            end_line: lines.len(),
        });
    }
    found
}

/// Lines taken by a leading `---` block. An unclosed one is not frontmatter.
fn frontmatter_len(lines: &[&str]) -> usize {
    let is_rule = |line: &str| line.trim_end() == "---";
    match lines.split_first() {
        Some((first, rest)) if is_rule(first.trim_start_matches('\u{feff}')) => rest
            .iter()
            .position(|line| is_rule(line))
            .map_or(0, |closing| closing + 2),
        _ => 0,
    }
}

struct Fence {
    mark: char,
    len: usize,
    indent: usize,
}

impl Fence {
    fn opened_by(line: &str) -> Option<Self> {
        let (indent, rest) = split_indent(line);
        let mark = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
        let info = rest.trim_start_matches(mark);
        let len = rest.len() - info.len();
        // A backtick in the info string makes the line inline code, not a fence.
        (indent <= 3 && len >= 3 && !(mark == '`' && info.contains('`'))).then_some(Self {
            mark,
            len,
            indent,
        })
    }

    fn is_closed_by(&self, line: &str) -> bool {
        let (indent, rest) = split_indent(line);
        let after = rest.trim_start_matches(self.mark);
        indent <= self.indent + 3 && rest.len() - after.len() >= self.len && after.trim().is_empty()
    }
}

fn split_indent(line: &str) -> (usize, &str) {
    let rest = line.trim_start_matches(' ');
    (line.len() - rest.len(), rest)
}

fn atx_heading(line: &str) -> Option<(usize, &str)> {
    let (indent, rest) = split_indent(line.trim_start_matches('\u{feff}'));
    let after = rest.trim_start_matches('#');
    let level = rest.len() - after.len();
    if indent > 3 || !(1..=6).contains(&level) || !after.starts_with([' ', '\t']) {
        return None;
    }
    let mut title = after.trim();
    // Closing `#`s go only when a space sets them apart, so `C#` keeps its own.
    let unclosed = title.trim_end_matches('#');
    if unclosed.is_empty() || unclosed.ends_with([' ', '\t']) {
        title = unclosed.trim_end();
    }
    (!title.is_empty()).then_some((level, title))
}

#[cfg(test)]
#[path = "../../tests/unit/domain/markdown.rs"]
mod tests;
