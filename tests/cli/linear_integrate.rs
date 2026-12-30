//! Integrating a child planned in Linear, and where its issue shows.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::linear_support::{Hall, abc};

#[test]
fn a_child_whose_text_moved_does_not_integrate() {
    let hall = Hall::new();
    hall.run(&["feature", "create", "shop"], 0);
    let create = ["feature", "create", "export", "--parent", "shop"];
    hall.run(&[&create[..], &["--issue", "ABC-1", "--short"]].concat(), 0);
    let plan = "# Export\n\n<!-- linear:ABC-1 -->\n<!-- /linear -->\n\n<!-- linear:ABC-2 -->\n<!-- /linear -->\n";
    hall.write("plan.md", plan);
    hall.run(&["plan", "refresh", "export"], 0);
    hall.run(&["plan", "approve", "export", "plan"], 0);
    hall.linear
        .set(&abc("Write an XLSX.", "One line per order."));

    let refused = hall.run(&["feature", "integrate", "export"], 2);

    assert_eq!(refused["code"], "linear.changed");
}

#[test]
fn status_and_connect_name_the_issue_without_asking_linear() {
    let hall = Hall::linked();
    hall.run(&["session", "start", "export", "--detached"], 0);
    let calls = hall.calls();

    for args in [
        &["feature", "status", "export"][..],
        &["plan", "status", "export"],
        &["session", "connect", "--feature", "export"],
    ] {
        assert_eq!(hall.run(args, 0)["linear"]["issue"], "ABC-1", "{args:?}");
    }

    assert_eq!(hall.calls(), calls);
}
