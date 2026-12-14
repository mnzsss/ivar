//! Order and class filter of the `context_inspect` stubs.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use camino::Utf8Path;
use serde_json::{Value, json};

use super::call;
use crate::test_support::seeded_hall;

const BIG: &str = "skill:.ivar/skills/zzz-big/SKILL.md";
const SMALL: &str = "skill:.ivar/skills/aaa-small/SKILL.md";

fn skill(root: &Utf8Path, name: &str, body: usize) {
    let dir = root.join(".ivar/skills").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!(
            "---\nname: {name}\ndescription: d\n---\n{}\n",
            "x".repeat(body)
        ),
    )
    .unwrap();
}

fn ids(page: &Value) -> Vec<&str> {
    page["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect()
}

#[test]
fn bytes_order_with_a_class_filter_lists_the_largest_first_and_pages() {
    let (_g, root) = seeded_hall();
    // Both are larger than any skill `ivar` ships, and id order is the reverse.
    skill(&root, "aaa-small", 40_000);
    skill(&root, "zzz-big", 50_000);
    let list = |args: Value| call(&root, &root, &args).unwrap();

    let page = list(json!({"sort": "bytes", "class": "skill", "limit": 50}));

    assert_eq!(ids(&page)[..2], [BIG, SMALL]);
    let sources = page["sources"].as_array().unwrap();
    assert!(sources.iter().all(|s| s["class"] == "skill"));
    let bytes: Vec<u64> = sources
        .iter()
        .map(|s| s["bytes"].as_u64().unwrap())
        .collect();
    assert!(bytes.windows(2).all(|pair| pair[0] >= pair[1]), "{bytes:?}");

    let first = list(json!({"sort": "bytes", "class": "skill", "limit": 1}));
    assert_eq!(first["next_cursor"], BIG);
    let next = list(json!({"sort": "bytes", "class": "skill", "limit": 1, "cursor": BIG}));
    assert_eq!(ids(&next), [SMALL]);
    let restarted =
        list(json!({"sort": "bytes", "class": "skill", "limit": 1, "cursor": "skill:gone"}));
    assert_eq!(ids(&restarted), [BIG]);

    let by_id = list(json!({"class": "skill", "limit": 50}));
    assert!(ids(&by_id).is_sorted());
    assert!(by_id["sources"][0].get("bytes").is_none());
}

#[test]
fn an_unknown_class_and_a_filter_on_one_source_are_refused() {
    let (_g, root) = seeded_hall();

    let unknown = call(&root, &root, &json!({"class": "skills"}));
    assert_eq!(unknown.unwrap_err(), "unknown context class");

    let opening = call(&root, &root, &json!({"source_id": BIG, "sort": "bytes"}));
    assert_eq!(
        opening.unwrap_err(),
        "sort and class apply only when listing stubs"
    );
}
