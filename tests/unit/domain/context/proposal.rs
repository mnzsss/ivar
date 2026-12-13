#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use super::*;

fn apply(old: &str, new: &str) -> String {
    let diff = unified_diff("a.md", Some(old), new);
    let patches = parse_diff(&diff).unwrap();
    assert_eq!(patches.len(), 1);
    apply_patch(old, &patches[0]).unwrap()
}

#[test]
fn a_diff_round_trips() {
    let old = "one\ntwo\n@gone.md\nthree\nfour\nfive\nsix\nseven\n";
    let new = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";
    assert_eq!(apply(old, new), new);
    assert_eq!(apply("a\nb", "a\nb\nc\n"), "a\nb\nc\n");
    assert_eq!(apply("a\nb\n", "a\nb"), "a\nb");
    assert_eq!(apply("", "x\n"), "x\n");
    assert_eq!(apply("x\n", ""), "");
}

#[test]
fn equal_texts_have_no_diff() {
    assert_eq!(unified_diff("a.md", Some("x\n"), "x\n"), "");
}

#[test]
fn a_new_file_diffs_from_dev_null() {
    let diff = unified_diff("n.md", None, "hi\n");
    assert!(diff.starts_with("--- /dev/null\n+++ b/n.md\n@@ -0,0 +1,1 @@\n"));
    let patch = &parse_diff(&diff).unwrap()[0];
    assert!(patch.creates);
    assert_eq!(apply_patch("", patch).unwrap(), "hi\n");
}

#[test]
fn a_patch_that_no_longer_fits_is_refused() {
    let diff = unified_diff("a.md", Some("a\nb\nc\n"), "a\nc\n");
    let patch = &parse_diff(&diff).unwrap()[0];
    assert!(apply_patch("a\nX\nc\n", patch).is_err());
}

#[test]
fn deletions_and_garbage_are_refused() {
    assert!(parse_diff("--- a/x\n+++ /dev/null\n").is_err());
    assert!(parse_diff("nonsense").is_err());
    assert!(parse_diff("").is_err());
}

#[test]
fn the_id_follows_origin_destination_and_edit() {
    let origin = Origin {
        path: "a.md".into(),
        source: None,
    };
    let destination = Destination {
        path: "a.md".into(),
        source: None,
        kind: "instruction".into(),
        exists: true,
    };
    let id = proposal_id(&origin, &destination, Some("d"));
    assert_eq!(id.len(), 12);
    assert_eq!(id, proposal_id(&origin, &destination, Some("d")));
    assert_ne!(id, proposal_id(&origin, &destination, Some("e")));
    assert_ne!(id, proposal_id(&origin, &destination, None));
}

#[test]
fn unsafe_paths_are_not_relative() {
    for bad in ["", "/etc/x", "../x", "a/../x", "a//b", "a\\b", "./a"] {
        assert!(!is_safe_relative(bad), "{bad}");
    }
    assert!(is_safe_relative("docs/a.md"));
}
