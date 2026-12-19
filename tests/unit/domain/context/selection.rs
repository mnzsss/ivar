#![allow(clippy::unwrap_used)]

use super::selection_mode;

#[test]
fn selection_defaults() {
    assert_eq!(selection_mode(Some((0, 175, 0)), None), Some(false));
    assert_eq!(selection_mode(Some((0, 176, 0)), None), Some(true));
    assert_eq!(selection_mode(Some((0, 179, 0)), Some(false)), Some(false));
    assert_eq!(selection_mode(None, None), None);
}

#[test]
fn catalog_projection_differs_at_codex_0176_default() {
    let fields = |version| {
        let mut fields = vec!["name", "location"];
        if selection_mode(Some(version), None) == Some(false) {
            fields.push("description");
        }
        fields
    };
    assert_eq!(fields((0, 175, 0)), ["name", "location", "description"]);
    assert_eq!(fields((0, 176, 0)), ["name", "location"]);
}
