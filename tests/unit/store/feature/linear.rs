#![allow(clippy::unwrap_used)]

use super::*;
use crate::store::layout::PORTABLE_PATHS;
use crate::test_support::utf8_temp_dir;

#[test]
fn a_feature_has_no_link_until_one_is_written_and_reads_back_what_was() {
    let (_guard, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let feature = FeatureName::new("checkout").unwrap();
    assert_eq!(LinearLink::read(&layout, &feature).unwrap(), None);

    let mut link = LinearLink::new("ABC-1".to_owned(), "https://linear.app/x".to_owned(), true);
    link.skipped.push(SkippedCheck {
        at: "2026-12-30T00:00:00Z".to_owned(),
        command: "plan approve".to_owned(),
        reason: "Linear is down".to_owned(),
        cause: "linear.unreachable".to_owned(),
    });
    link.write(&layout, &feature).unwrap();

    assert_eq!(LinearLink::read(&layout, &feature).unwrap(), Some(link));
}

#[test]
fn the_link_travels_in_the_snapshot() {
    let layout = Layout::at("/hall");
    let feature = FeatureName::new("checkout").unwrap();
    let path = layout.linear_link(&feature);
    let inside = path.strip_prefix(layout.feature_dir(&feature)).unwrap();
    assert!(PORTABLE_PATHS.contains(&inside.as_str()), "{inside}");
}

#[test]
fn a_field_that_can_break_its_line_is_neither_read_nor_written() {
    let (_guard, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let feature = FeatureName::new("checkout").unwrap();
    let path = layout.linear_link(&feature);
    for (field, issue, url) in [
        ("`url`", "ABC-1", "https://linear.app/x\ntouch x"),
        ("`issue`", "ABC-1\ntouch x", "https://linear.app/x"),
    ] {
        let link = LinearLink::new(issue.to_owned(), url.to_owned(), false);
        assert_eq!(
            link.write(&layout, &feature).unwrap_err().code,
            "linear.link_invalid"
        );
        assert!(!path.exists());

        fs::ensure_dir(&layout.planning_dir(&feature)).unwrap();
        fs::write_text(&path, &serde_json::to_string(&link).unwrap()).unwrap();
        let refused = LinearLink::read(&layout, &feature).unwrap_err();
        assert_eq!(refused.code, "linear.link_invalid");
        let shown = format!("{refused:?}");
        assert!(shown.contains(path.as_str()), "{shown}");
        assert!(shown.contains(field), "{shown}");
        assert!(!shown.contains("touch"), "{shown}");
        fs::remove_file(&path).unwrap();
    }
}
