#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rstest::rstest;

use super::*;

/// A header as an upstream repository writes it: fields `ivar` does not know,
/// a comment, a folded description and a list at the margin.
const UPSTREAM: &str = "---\nname: pdf\nlicense: MIT\ndescription: >-\n  Reads a PDF.\n\n  Use when: asked.\nsource:\n  repo: old/repo\n  path: a\n\n# tools the skill may call\nallowed-tools:\n- Bash(gh pr view:*)\n- Read\nmetadata: {version: \"1.10\"}\n---\n\n# Body\n---\nend";

#[test]
fn setting_a_key_leaves_every_other_line_as_it_was() {
    let edited = set_key(UPSTREAM, "source", &BTreeMap::from([("repo", "new/repo")])).unwrap();

    assert_eq!(
        edited,
        UPSTREAM.replace("  repo: old/repo\n  path: a\n", "  repo: new/repo\n")
    );
}

#[test]
fn removing_a_key_takes_only_its_own_lines() {
    assert_eq!(
        remove_key(UPSTREAM, "source").unwrap(),
        UPSTREAM.replace("source:\n  repo: old/repo\n  path: a\n", "")
    );
    assert_eq!(
        remove_key(UPSTREAM, "allowed-tools").unwrap(),
        UPSTREAM.replace("allowed-tools:\n- Bash(gh pr view:*)\n- Read\n", "")
    );
    assert_eq!(
        remove_key(UPSTREAM, "description").unwrap(),
        UPSTREAM.replace(
            "description: >-\n  Reads a PDF.\n\n  Use when: asked.\n",
            ""
        )
    );
}

#[rstest]
#[case::missing_key_goes_last("---\nname: a\n---\nbody", "---\nname: a\nrepos:\n- x\n---\nbody")]
#[case::empty_block("---\n---\nbody", "---\nrepos:\n- x\n---\nbody")]
#[case::no_header("body", "---\nrepos:\n- x\n---\nbody")]
#[case::windows_line_endings(
    "---\r\nname: a\r\nrepos: [y]\r\n---\r\nbody\r\n",
    "---\r\nname: a\r\nrepos:\r\n- x\r\n---\r\nbody\r\n"
)]
#[case::quoted_key(
    "---\n\"repos\": [y]\nname: a\n---\n",
    "---\nrepos:\n- x\nname: a\n---\n"
)]
#[case::a_longer_key_is_another_key(
    "---\nrepos-extra: y\n---\n",
    "---\nrepos-extra: y\nrepos:\n- x\n---\n"
)]
#[case::the_same_word_inside_a_text_is_not_the_key(
    "---\ndescription: |\n  repos: y\nname: a\n---\n",
    "---\ndescription: |\n  repos: y\nname: a\nrepos:\n- x\n---\n"
)]
fn setting_a_key(#[case] source: &str, #[case] expected: &str) {
    assert_eq!(set_key(source, "repos", &["x"]).unwrap(), expected);
}

#[test]
fn a_header_on_one_line_keeps_every_key() {
    let edited = set_key(
        "---\n{name: a, license: MIT, source: old}\n---\nbody",
        "source",
        &"new",
    )
    .unwrap();

    let keys: BTreeMap<String, String> = parse(&edited).unwrap();
    assert_eq!(
        keys,
        BTreeMap::from(
            [("name", "a"), ("license", "MIT"), ("source", "new")]
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
        )
    );
    assert!(edited.ends_with("---\nbody"), "{edited}");
}

#[test]
fn removing_a_key_that_is_not_there_changes_nothing() {
    for source in ["---\nname: a\n---\nbody", "---\r\nname: a\r\n---\r\nbody"] {
        assert_eq!(remove_key(source, "source").unwrap(), source);
    }
}

#[test]
fn a_header_that_is_not_valid_yaml_is_an_error_not_a_guess() {
    let source = "---\ndescription: Use when: asked\n---\nbody";
    assert!(matches!(
        set_key(source, "source", &"x").unwrap_err(),
        FrontmatterError::Invalid(_)
    ));
}

#[rstest]
#[case::a_text_with_a_colon(
    "---\nname: a\ndescription: Use when: \"asked\"\nlicense: MIT\n---\nbody",
    "---\nname: a\ndescription: \"Use when: \\\"asked\\\"\"\nlicense: MIT\n---\nbody"
)]
#[case::a_first_character_yaml_reserves(
    "---\r\ndescription: @me reads [it]\r\n---\r\n",
    "---\r\ndescription: \"@me reads [it]\"\r\n---\r\n"
)]
#[case::beside_a_list_that_goes_on_in_the_next_line(
    "---\ndescription: Use when: asked\nallowed-tools: [Read,\n  Bash]\n---\n",
    "---\ndescription: \"Use when: asked\"\nallowed-tools: [Read,\n  Bash]\n---\n"
)]
#[case::beside_a_quoted_text_that_goes_on_in_the_next_line(
    "---\nlicense: \"MIT, see\n\n  the file\"\ndescription: Use when: asked\n---\n",
    "---\nlicense: \"MIT, see\n\n  the file\"\ndescription: \"Use when: asked\"\n---\n"
)]
#[case::a_header_that_can_be_read(
    "---\ndescription: 'Use when: asked'\n---\n",
    "---\ndescription: 'Use when: asked'\n---\n"
)]
#[case::what_quotes_do_not_fix("---\nname: a\nname: b\n---\n", "---\nname: a\nname: b\n---\n")]
fn only_a_value_that_breaks_the_header_gains_quotes(#[case] source: &str, #[case] expected: &str) {
    assert_eq!(repaired(source), expected);
}

#[test]
fn a_value_that_yaml_would_misread_is_quoted() {
    let edited = set_key("", "description", &"Use when: \"asked\" # now").unwrap();

    let keys: BTreeMap<String, String> = parse(&edited).unwrap();
    assert_eq!(
        keys.get("description").map(String::as_str),
        Some("Use when: \"asked\" # now")
    );
}

#[test]
fn a_commit_is_always_written_in_quotes() {
    let edited = set_key("", "sha", &Quoted("772ddef")).unwrap();
    assert_eq!(edited, "---\nsha: \"772ddef\"\n---\n");
}
