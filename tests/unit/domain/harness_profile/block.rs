use super::*;

const PROVIDERS: [Instructions; 2] = [Instructions::Claude, Instructions::Codex];

#[test]
fn composes_common_first_and_keeps_literals_and_closed_fences() {
    for kind in PROVIDERS {
        let common = "Use `@literal`.\n\n```\n@inside\n```\n";
        let specific = "~~~\n@other\n~~~\n";
        let block = compose(kind, &[common, specific]).unwrap_or_default();
        assert_eq!(
            block,
            format!(
                "{START}\n{}\n\n{}\n{END}",
                common.trim_end(),
                specific.trim_end()
            )
        );
    }
}

#[test]
fn refuses_a_fence_left_open_across_fragments_and_versioned_markers() {
    for kind in PROVIDERS {
        assert!(compose(kind, &["```\n", "```\n@path\n```\n"]).is_err());
        assert!(compose(kind, &[START]).is_err());
    }
}

#[test]
fn inserts_and_removes_without_touching_other_bytes() {
    for kind in PROVIDERS {
        let block = compose(kind, &["Shared"]).unwrap_or_default();
        for (document, separator) in [("@local.md\n", "\n"), ("tail", "\n\n"), ("", "")] {
            let installed = place(kind, document, Some(&block), None).unwrap_or_default();
            assert_eq!(installed, format!("{document}{separator}{block}\n"));
            assert_eq!(
                place(kind, &installed, None, Some(Added::Separator(separator))).as_deref(),
                Ok(document)
            );
        }
        let edited = format!("before\n\n{block}\nafter\n");
        let replaced = compose(kind, &["New"]).unwrap_or_default();
        assert_eq!(
            place(kind, &edited, Some(&replaced), None),
            Ok(format!("before\n\n{replaced}\nafter\n"))
        );
    }
}

#[test]
fn repeats_only_the_whole_text_of_the_block() {
    for kind in PROVIDERS {
        let block = compose(kind, &["Common\n", "Own\n"]).unwrap_or_default();
        for text in ["Common\n\nOwn", "Common\n\nOwn\n", "Common\n\nOwn\r\n\n"] {
            assert!(repeats(text, &block), "{text:?}");
        }
        for text in [
            "",
            "Common",
            "Common\n\nOwn\nMore\n",
            "Intro\nCommon\n\nOwn\n",
            "\nCommon\n\nOwn\n",
            "Common\n\nOwn \n",
        ] {
            assert!(!repeats(text, &block), "{text:?}");
        }
        let empty = compose(kind, &["\n"]).unwrap_or_default();
        for text in ["", "\n", "\r\n"] {
            assert!(!repeats(text, &empty), "{text:?}");
        }
    }
}

#[test]
fn a_removal_puts_the_replaced_text_back_in_place_of_the_block() {
    for kind in PROVIDERS {
        let block = compose(kind, &["Shared"]).unwrap_or_default();
        for original in ["Shared", "Shared\n", "Shared\r\n"] {
            let added = Some(Added::Replacement(original));
            assert_eq!(
                place(kind, &format!("{block}\n"), None, added).as_deref(),
                Ok(original)
            );
            let line = if original.ends_with('\n') {
                original.to_owned()
            } else {
                format!("{original}\n")
            };
            assert_eq!(
                place(kind, &format!("Before\n{block}\nAfter\n"), None, added),
                Ok(format!("Before\n{line}After\n"))
            );
        }
    }
}

#[test]
fn refuses_unsafe_markers_and_changed_import_meaning() {
    for kind in PROVIDERS {
        let block = compose(kind, &["Shared"]).unwrap_or_default();
        // An open local fence would swallow the markers.
        assert!(place(kind, "```\nopen\n", Some(&block), None).is_err());
        for document in [
            format!("{START}\n"),
            format!("{END}\n{START}\n"),
            format!("{block}\n{block}\n"),
            format!("```\n{block}\n```\n"),
            format!("Say `{START}` and `{END}`\n"),
        ] {
            assert!(
                place(kind, &document, Some(&block), None).is_err(),
                "{document}"
            );
        }
    }
    // Removing the block would let an open span reach a later import.
    let block = format!("{START}\n`\n{END}");
    let document = format!("`\n{block}\n@local.md`\n");
    assert!(place(Instructions::Claude, &document, None, None).is_err());
}
