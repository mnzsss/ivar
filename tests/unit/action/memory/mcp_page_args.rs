use serde_json::{Map, Value, json};

use super::{apply_metadata, body_arg, patched_fields, render, replace_once};
use crate::domain::memory_page::{PageMeta, Relation};

fn relation(kind: &str, target: &str) -> Relation {
    Relation {
        kind: kind.to_owned(),
        target: target.to_owned(),
    }
}

fn fields(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

mod body_arg {
    use super::{body_arg, json};

    #[test]
    fn no_body() {
        assert_eq!(body_arg(&json!({})), "");
    }

    #[test]
    fn an_empty_body() {
        assert_eq!(body_arg(&json!({"body": ""})), "");
    }

    #[test]
    fn a_body_that_ends_in_a_newline() {
        assert_eq!(body_arg(&json!({"body": "Why.\n"})), "Why.\n");
    }

    #[test]
    fn a_body_without_its_last_newline() {
        assert_eq!(body_arg(&json!({"body": "Why."})), "Why.\n");
    }

    #[test]
    fn a_body_that_is_not_text() {
        assert_eq!(body_arg(&json!({"body": 5})), "");
    }
}

mod apply_metadata {
    use super::{PageMeta, apply_metadata, json, relation};

    fn seeded() -> PageMeta {
        PageMeta {
            tags: vec!["old".to_owned()],
            pinned: true,
            relations: vec![relation("supersedes", "decision/old")],
            expires_at: Some("2027-01-01T00:00:00Z".to_owned()),
            ..PageMeta::default()
        }
    }

    #[test]
    fn no_metadata_leaves_the_page_as_it_was() {
        let mut meta = seeded();
        assert_eq!(apply_metadata(&mut meta, &json!({"body": "x"})), Ok(()));
        assert_eq!(meta, seeded());
    }

    #[test]
    fn every_field_set() {
        let mut meta = PageMeta::default();
        assert_eq!(
            apply_metadata(
                &mut meta,
                &json!({
                    "tags": ["mcp"], "pinned": true,
                    "relations": [{"type": "supersedes", "target": "decision/old-pick"}],
                    "expires_at": "2027-01-01T00:00:00Z"
                })
            ),
            Ok(())
        );
        assert_eq!(
            meta,
            PageMeta {
                tags: vec!["mcp".to_owned()],
                pinned: true,
                relations: vec![relation("supersedes", "decision/old-pick")],
                expires_at: Some("2027-01-01T00:00:00Z".to_owned()),
                ..PageMeta::default()
            }
        );
    }

    #[test]
    fn empty_lists_and_false_clear_tags_relations_and_pin() {
        let mut meta = seeded();
        assert_eq!(
            apply_metadata(
                &mut meta,
                &json!({"tags": [], "relations": [], "pinned": false})
            ),
            Ok(())
        );
        assert_eq!(
            meta,
            PageMeta {
                expires_at: Some("2027-01-01T00:00:00Z".to_owned()),
                ..PageMeta::default()
            }
        );
    }

    #[test]
    fn a_null_expiry_clears_it() {
        let mut meta = seeded();
        assert_eq!(
            apply_metadata(&mut meta, &json!({"expires_at": null})),
            Ok(())
        );
        assert_eq!(
            meta,
            PageMeta {
                expires_at: None,
                ..seeded()
            }
        );
    }

    #[test]
    fn an_expiry_that_is_not_text_is_ignored() {
        let mut meta = seeded();
        assert_eq!(apply_metadata(&mut meta, &json!({"expires_at": 5})), Ok(()));
        assert_eq!(meta, seeded());
    }

    #[test]
    fn tags_that_are_not_text_are_dropped() {
        let mut meta = PageMeta::default();
        assert_eq!(
            apply_metadata(&mut meta, &json!({"tags": ["a", 1, null, "b"]})),
            Ok(())
        );
        assert_eq!(meta.tags, ["a", "b"]);
    }

    #[test]
    fn a_relation_without_a_type_or_a_target_is_refused() {
        for relation in [
            json!({"target": "decision/x"}),
            json!({"type": "y"}),
            json!({"type": "", "target": "decision/x"}),
            json!({"type": "y", "target": " "}),
            json!({"type": 1, "target": "decision/x"}),
            json!({"type": "y", "target": null}),
            json!("decision/x"),
        ] {
            let mut meta = seeded();
            assert_eq!(
                apply_metadata(&mut meta, &json!({"relations": [relation]})),
                Err(format!("a relation needs `type` and `target`: {relation}"))
            );
        }
    }

    #[test]
    fn a_relation_target_that_names_no_page_is_refused() {
        assert_eq!(
            apply_metadata(
                &mut PageMeta::default(),
                &json!({"relations": [{"type": "see", "target": "old-pick"}]}),
            ),
            Err(
                "relation target `old-pick` names no page: write `<kind>/<slug>` or the page's \
                 path, `docs/memory/<kind>/<slug>.md`"
                    .to_owned()
            )
        );
    }

    #[test]
    fn a_relation_target_is_kept_as_it_came() {
        let target = " ./docs/memory/decision/old.md#why ";
        let mut meta = PageMeta::default();
        assert_eq!(
            apply_metadata(
                &mut meta,
                &json!({"relations": [{"type": "see", "target": target}]})
            ),
            Ok(())
        );
        assert_eq!(meta.relations, [relation("see", target)]);
    }

    #[test]
    fn relations_that_are_not_a_list_are_refused() {
        for relations in [json!("decision/x"), json!({}), json!(1), json!(true)] {
            assert_eq!(
                apply_metadata(&mut seeded(), &json!({"relations": relations})),
                Err("`relations` must be a list of `{type, target}`".to_owned())
            );
        }
    }

    #[test]
    fn null_relations_change_nothing() {
        let mut meta = seeded();
        assert_eq!(
            apply_metadata(&mut meta, &json!({"relations": null})),
            Ok(())
        );
        assert_eq!(meta, seeded());
    }
}

mod render {
    use super::{PageMeta, json, render};

    #[test]
    fn a_title_and_a_body() {
        assert_eq!(
            render("Pick one", PageMeta::default(), &json!({}), "Why.\n").as_deref(),
            Ok("---\ntitle: \"Pick one\"\n---\nWhy.\n")
        );
    }

    #[test]
    fn a_title_with_quotes() {
        assert_eq!(
            render("Pick \"one\"", PageMeta::default(), &json!({}), "").as_deref(),
            Ok("---\ntitle: \"Pick \\\"one\\\"\"\n---\n")
        );
    }

    #[test]
    fn every_field_set() {
        let args = json!({
            "tags": ["mcp"], "pinned": true,
            "relations": [{"type": "supersedes", "target": "decision/old-pick"}],
            "expires_at": "2027-01-01T00:00:00Z"
        });
        assert_eq!(
            render("Pick one", PageMeta::default(), &args, "Why.\n").as_deref(),
            Ok(
                "---\ntitle: \"Pick one\"\ntags: [\"mcp\"]\npinned: true\nrelations:\n  \
             - type: \"supersedes\"\n    target: \"decision/old-pick\"\n\
             expires_at: \"2027-01-01T00:00:00Z\"\n---\nWhy.\n"
            )
        );
    }
}

mod patched_fields {
    use super::{PageMeta, fields, json, patched_fields, relation};

    const SOURCE: &str = "---\ntitle: Keep\nkind: decision\nowner: gabriel\nreview:\n  every: monthly\ntags: [old]\n---\nBody.\n";

    #[test]
    fn unknown_fields_and_the_declared_kind_are_kept() {
        let meta = PageMeta {
            tags: vec!["new".to_owned()],
            ..PageMeta::default()
        };
        assert_eq!(
            patched_fields(SOURCE, &meta),
            Ok(fields(json!({
                "title": "Keep", "kind": "decision", "owner": "gabriel",
                "review": {"every": "monthly"}, "tags": ["new"]
            })))
        );
    }

    #[test]
    fn every_field_set() {
        let meta = PageMeta {
            tags: vec!["new".to_owned()],
            pinned: true,
            relations: vec![relation("supersedes", "decision/old")],
            expires_at: Some("2027-01-01T00:00:00Z".to_owned()),
            ..PageMeta::default()
        };
        assert_eq!(
            patched_fields("---\ntitle: T\n---\n", &meta),
            Ok(fields(json!({
                "title": "T", "tags": ["new"], "pinned": true,
                "relations": [{"type": "supersedes", "target": "decision/old"}],
                "expires_at": "2027-01-01T00:00:00Z"
            })))
        );
    }

    #[test]
    fn empty_metadata_removes_its_fields() {
        let source = "---\ntitle: T\ntags: [a]\npinned: true\nrelations:\n  - type: x\n    target: y\nexpires_at: \"2027-01-01T00:00:00Z\"\n---\n";
        assert_eq!(
            patched_fields(source, &PageMeta::default()),
            Ok(fields(json!({"title": "T"})))
        );
    }

    #[test]
    fn a_page_without_frontmatter() {
        let meta = PageMeta {
            pinned: true,
            ..PageMeta::default()
        };
        assert_eq!(
            patched_fields("Body.\n", &meta),
            Ok(fields(json!({"pinned": true})))
        );
    }

    #[test]
    fn frontmatter_that_is_not_yaml() {
        assert!(patched_fields("---\n: [\n---\n", &PageMeta::default()).is_err());
    }
}

mod replace_once {
    use super::replace_once;

    #[test]
    fn text_that_appears_once() {
        assert_eq!(
            replace_once("Use A because A.\n", "because A", "because B"),
            Ok("Use A because B.\n".to_owned())
        );
    }

    #[test]
    fn text_replaced_by_nothing() {
        assert_eq!(replace_once("a b\n", " b", ""), Ok("a\n".to_owned()));
    }

    #[test]
    fn text_that_does_not_appear() {
        assert_eq!(
            replace_once("a a\n", "missing", "b"),
            Err("`old` must appear exactly once in the body (found 0)".to_owned())
        );
    }

    #[test]
    fn text_that_appears_twice() {
        assert_eq!(
            replace_once("a a\n", "a", "b"),
            Err("`old` must appear exactly once in the body (found 2)".to_owned())
        );
    }
}
