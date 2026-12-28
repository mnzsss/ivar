use super::*;

fn spans(text: &str) -> Vec<(usize, String, usize, usize)> {
    headings(text)
        .into_iter()
        .map(|h| (h.level, h.title, h.start_line, h.end_line))
        .collect()
}

fn titles(text: &str) -> Vec<String> {
    headings(text).into_iter().map(|h| h.title).collect()
}

#[test]
fn a_section_ends_before_the_next_heading_of_its_level_or_higher() {
    let found = spans("intro\n# Guide\na\n## Install\nb\n### Linux\nc\n## Use\nd\n# Notes\ne\n");

    assert_eq!(
        found,
        [
            (1, "Guide".to_owned(), 2, 9),
            (2, "Install".to_owned(), 4, 7),
            (3, "Linux".to_owned(), 6, 7),
            (2, "Use".to_owned(), 8, 9),
            (1, "Notes".to_owned(), 10, 11),
        ]
    );
}

#[test]
fn up_to_three_spaces_and_a_space_or_tab_make_a_heading() {
    let text = "   # Three\n    # Four\n#\tTab\n#None\n###### Six\n####### Seven\n";

    assert_eq!(titles(text), ["Three", "Tab", "Six"]);
}

#[test]
fn closing_hashes_leave_the_title() {
    let text = "# Closed ##\n# C#\n## Spaced #  \n# F# and C# ###\n";

    assert_eq!(titles(text), ["Closed", "C#", "Spaced", "F# and C#"]);
}

#[test]
fn a_heading_without_a_title_or_an_underline_does_not_count() {
    let text = "#\n## \n### ###\nTitle\n===\nOther\n---\n";

    assert!(headings(text).is_empty());
}

#[test]
fn a_hash_inside_a_code_fence_does_not_count() {
    let text = "```sh\n# a\n```\n~~~\n# b\n~~~\n````\n```\n# c\n````\n~~~\n```\n# d\n~~~~\n\
                ```\n``` not a close\n# e\n```\n  ```\n  # f\n  ```\n# Real\n";

    assert_eq!(titles(text), ["Real"]);
}

#[test]
fn inline_backticks_open_no_fence() {
    assert_eq!(titles("``` a `b` ```\n# Real\n"), ["Real"]);
}

#[test]
fn a_hash_in_the_frontmatter_does_not_count() {
    assert_eq!(titles("---\n# comment\nk: v\n---\n# Real\n"), ["Real"]);
    // An unclosed `---` is a thematic break, not frontmatter.
    assert_eq!(titles("---\n# Real\n"), ["Real"]);
}

#[test]
fn only_md_and_mdx_are_markdown() {
    assert!(is_markdown("docs/a.md"));
    assert!(is_markdown("a.mdx"));
    assert!(is_markdown("README.MD"));
    assert!(!is_markdown("a.rst"));
    assert!(!is_markdown("src/md.rs"));
    assert!(!is_markdown("md"));
}
