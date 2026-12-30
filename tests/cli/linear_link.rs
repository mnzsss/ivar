//! A feature whose `planning/linear.json` is damaged or gone.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::linear_support::Hall;

const LINK: &str = "planning/linear.json";
const REFRESH: [&str; 3] = ["plan", "refresh", "export"];
const CONNECT: [&str; 4] = ["session", "connect", "--feature", "export"];
const ADDRESS: &str = "https://linear.app/acme/issue/ABC-1/some-title";

fn remove_link(hall: &Hall) {
    std::fs::remove_file(hall.root.join(".ivar/features/export").join(LINK)).unwrap();
}

#[test]
fn an_address_that_would_run_as_a_command_is_refused_and_comes_back_from_the_copy() {
    let hall = Hall::linked();
    hall.run(&["session", "start", "export", "--detached"], 0);
    hall.write(LINK, &hall.read(LINK).replace("some-title", "x\\ntouch x"));
    let copy = hall.read("requirements.md");
    hall.write("requirements.md", &copy.replace("some-title", "x\ttouch x"));

    for args in [&CONNECT[..], &REFRESH[..]] {
        assert_eq!(hall.run(args, 2)["code"], "linear.link_invalid", "{args:?}");
    }

    // The way out the refusal names.
    remove_link(&hall);
    hall.run(&REFRESH, 0);
    assert_eq!(hall.run(&CONNECT, 0)["linear"]["url"], ADDRESS);
    assert_eq!(hall.read("requirements.md"), copy);
}

#[test]
fn a_copy_that_names_no_issue_is_not_taken_for_a_feature_planned_on_disk() {
    let hall = Hall::linked();
    let copy = hall.read("requirements.md");
    remove_link(&hall);
    hall.write(
        "requirements.md",
        &copy.replace(ADDRESS, "https://linear.app/acme"),
    );
    assert_eq!(hall.run(&REFRESH, 2)["code"], "linear.link_missing");

    hall.write("requirements.md", &copy.replace(ADDRESS, "ABC-1"));
    hall.run(&REFRESH, 0);
    assert_eq!(hall.read("requirements.md"), copy);
}

#[test]
fn a_short_path_has_no_copy_so_its_link_is_corrected_in_place() {
    let hall = Hall::new();
    hall.run(
        &["feature", "create", "export", "--issue", "ABC-1", "--short"],
        0,
    );
    let link = hall.read(LINK);
    hall.write(LINK, &link.replace("some-title", "x\\ntouch x"));
    let refused = hall.run(&REFRESH, 2);
    assert_eq!(refused["code"], "linear.link_invalid");
    let way_out = refused["fix_actions"][0]["what"].as_str().unwrap();
    assert!(
        way_out.starts_with("Correct `url` in the file"),
        "{way_out}"
    );

    hall.write(LINK, &link.replace(ADDRESS, "ABC-1"));
    assert_eq!(hall.run(&REFRESH, 0)["linear"]["url"], ADDRESS);
}
