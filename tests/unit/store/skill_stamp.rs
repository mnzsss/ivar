#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

fn source() -> ExternalRef {
    ExternalRef {
        repo: "owner/toolkit".to_owned(),
        path: "skills/pdf".to_owned(),
        git_ref: "main".to_owned(),
        sha: None,
        categories: Vec::new(),
    }
}

fn stamped(raw: &str, repos: Option<&[String]>) -> String {
    stamp(
        raw,
        &Stamp {
            name: "pdf",
            description: Some("from the listing"),
            source: &source(),
            repos,
        },
    )
    .unwrap()
}

const SOURCE: &str = "source:\n  repo: owner/toolkit\n  path: skills/pdf\n  ref: main\n";

#[test]
fn the_fields_ivar_does_not_use_stay_as_the_author_wrote_them() {
    let raw = "---\nname: PDF tools\nlicense: MIT\nallowed-tools: Read, Bash(gh:*)\nmetadata:\n  version: \"1.10\"\n---\nbody\n";

    assert_eq!(
        stamped(raw, None),
        raw.replace("---\nbody", &format!("{SOURCE}---\nbody"))
    );
}

#[test]
fn a_source_the_file_already_had_is_replaced() {
    let raw = "---\nsource:\n  repo: someone/else\n  path: x\n  ref: y\nname: pdf\n---\nbody\n";

    assert_eq!(
        stamped(raw, None),
        format!("---\n{SOURCE}name: pdf\n---\nbody\n")
    );
}

#[test]
fn the_repos_of_the_file_are_kept_removed_or_replaced() {
    let raw = "---\nname: pdf\nrepos: [upstream]\n---\nbody\n";

    assert!(stamped(raw, None).contains("repos: [upstream]\n"));
    assert!(!stamped(raw, Some(&[])).contains("repos"));
    let scoped = parse_frontmatter(&stamped(raw, Some(&["mine".to_owned()])))
        .unwrap()
        .unwrap();
    assert_eq!(scoped.repos, ["mine"]);
}

/// Agents take the name from the folder when the header has none.
#[test]
fn a_header_without_a_name_gains_only_the_name() {
    let raw = "---\ndescription: Reads PDFs.\nlicense: MIT\n---\nbody\n";

    assert_eq!(
        stamped(raw, None),
        raw.replace("---\nbody", &format!("{SOURCE}name: pdf\n---\nbody"))
    );
}

#[test]
fn a_source_of_the_authors_own_is_replaced_and_the_rest_stays() {
    let raw = "---\nname: pdf\nsource: https://example.com/pdf\nlicense: MIT\n---\nbody\n";

    assert_eq!(
        stamped(raw, None),
        format!("---\nname: pdf\n{SOURCE}license: MIT\n---\nbody\n")
    );
}

/// `description: Use when: asked` is not YAML, and some agents read it anyway.
#[test]
fn a_description_that_breaks_the_header_is_kept_in_quotes() {
    let raw = "---\nname: pdf\ndescription: Use when: asked\nlicense: MIT\n---\nbody\n";

    assert_eq!(
        stamped(raw, None),
        raw.replace("Use when: asked", "\"Use when: asked\"")
            .replace("---\nbody", &format!("{SOURCE}---\nbody"))
    );
}

#[test]
fn a_file_without_a_header_that_can_be_read_gets_one() {
    for raw in ["body\n", "---\nname: a\nname: b\n---\nbody\n"] {
        let text = stamped(raw, None);

        let header = parse_frontmatter(&text).unwrap().unwrap();
        assert_eq!(header.name, "pdf");
        assert_eq!(header.description.as_deref(), Some("from the listing"));
        assert_eq!(header.source, Some(source()));
        assert!(text.ends_with("---\nbody\n"), "{text}");
    }
}
