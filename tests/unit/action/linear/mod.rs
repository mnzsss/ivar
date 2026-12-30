#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::{Value, json};

use super::*;
use crate::action::hall::{InitInput, init};
use crate::domain::linear::requirements;
use crate::test_support::hall_root;

use fake_linear::{FakeLinear, issue as raw};

struct Fixture {
    _guard: tempfile::TempDir,
    linear: FakeLinear,
    ctx: Ctx,
    layout: Layout,
    feature: FeatureName,
}

/// A new hall that declares `linear` as its Linear server.
pub(super) fn hall(linear: &FakeLinear) -> (tempfile::TempDir, Layout) {
    let (guard, root) = hall_root();
    let input = InitInput {
        path: ".".into(),
        name: Some("acme".to_owned()),
        provider: None,
        git: false,
        origin: None,
    };
    init(&Ctx::new(root.clone()), &input).unwrap();
    linear.declare(&root);
    (guard, Layout::at(root))
}

/// A feature linked to ABC-1, with `requirements.md` equal to Linear.
fn fixture() -> Fixture {
    let linear = FakeLinear::start(&abc("Write a CSV."));
    let (guard, layout) = hall(&linear);
    let feature = FeatureName::new("export").unwrap();
    let issue: Issue = serde_json::from_value(abc("Write a CSV.")).unwrap();
    LinearLink::new("ABC-1".to_owned(), issue.task.url.clone(), false)
        .write(&layout, &feature)
        .unwrap();
    fs::write_text(
        &layout.plan_dir(&feature).join("requirements.md"),
        &requirements(&issue),
    )
    .unwrap();
    Fixture {
        _guard: guard,
        linear,
        ctx: Ctx::new(layout.root()),
        layout,
        feature,
    }
}

fn abc(description: &str) -> Value {
    raw("ABC-1", "Export orders", description)
}

impl Fixture {
    fn compare(&self, skip: Option<&str>) -> Result<Unchanged, Failure> {
        let ctx = self.ctx.clone().with_linear_skip(skip.map(str::to_owned));
        require_unchanged(
            &ctx,
            &self.layout,
            &self.feature,
            Gate::Plan,
            "plan approve",
        )
    }

    fn check(&self, skip: Option<&str>) -> Result<Vec<Warning>, Failure> {
        self.compare(skip)?.record(&self.layout, &self.feature)
    }

    fn skipped(&self) -> Vec<SkippedCheck> {
        LinearLink::read(&self.layout, &self.feature)
            .unwrap()
            .unwrap()
            .skipped
    }
}

#[test]
fn an_equal_text_passes_and_a_changed_one_is_refused_with_the_difference() {
    let fixture = fixture();
    assert!(fixture.check(None).unwrap().is_empty());

    fixture.linear.set(&abc("Write an XLSX."));
    // The flag is for a Linear that cannot be read, never for a difference.
    for skip in [None, Some("in a hurry")] {
        let failure = fixture.check(skip).unwrap_err();
        assert_eq!(failure.code, "linear.changed");
        let actual = failure.actual.unwrap();
        assert!(actual.contains("-Write a CSV."), "{actual}");
        assert!(actual.contains("+Write an XLSX."), "{actual}");
    }
    assert!(fixture.skipped().is_empty());
}

#[test]
fn the_way_out_of_a_change_is_for_a_person_and_says_what_a_refresh_does_not_fix() {
    let fixture = fixture();
    let ways_out = || -> Vec<(&'static str, bool)> {
        let failure = fixture.check(None).unwrap_err();
        assert_eq!(failure.code, "linear.changed");
        let fixes = failure.fix_actions.iter();
        fixes.map(|fix| (fix.code, fix.safe)).collect()
    };
    fixture.linear.set(&abc("Write an XLSX."));
    assert_eq!(ways_out(), [("linear.refresh", false)]);

    let analysis = fixture
        .layout
        .plan_dir(&fixture.feature)
        .join("analysis.md");
    fs::write_text(&analysis, "# Analysis\n").unwrap();
    assert_eq!(
        ways_out(),
        [("linear.refresh", false), ("linear.fix_problems", false)]
    );
}

#[test]
fn a_linear_that_cannot_be_read_stops_unless_a_person_gives_a_reason() {
    let fixture = fixture();
    fixture.linear.fail(Some(500));

    let failure = fixture.check(None).unwrap_err();
    assert_eq!(failure.code, "linear.unreachable");
    assert!(
        failure
            .fix_actions
            .iter()
            .any(|fix| fix.code == "linear.skip_check")
    );
    assert_eq!(
        fixture.check(Some("  ")).unwrap_err().code,
        "linear.skip_reason_required"
    );
    assert!(fixture.skipped().is_empty());

    let warnings = fixture.check(Some("Linear is down")).unwrap();
    assert_eq!(warnings[0].code, "linear.check_skipped");
    assert!(warnings[0].is_advisory());
    let skipped = fixture.skipped();
    assert_eq!(skipped[0].reason, "Linear is down");
    assert_eq!(skipped[0].cause, "linear.unreachable");
    assert_eq!(skipped[0].command, "plan approve");
}

#[test]
fn a_skip_is_added_to_the_link_as_it_is_when_the_command_goes_on() {
    let fixture = fixture();
    fixture.linear.fail(Some(500));
    let unchanged = fixture.compare(Some("Linear is down")).unwrap();
    assert!(fixture.skipped().is_empty(), "the command can still refuse");

    // Another command goes on first.
    fixture.check(Some("in a hurry")).unwrap();
    unchanged.record(&fixture.layout, &fixture.feature).unwrap();

    let reasons: Vec<String> = fixture.skipped().into_iter().map(|s| s.reason).collect();
    assert_eq!(reasons, ["in a hurry", "Linear is down"]);
}

#[test]
fn a_feature_planned_on_disk_never_reaches_linear_and_a_copy_without_its_link_is_refused() {
    let fixture = fixture();
    fs::remove_file(&fixture.layout.linear_link(&fixture.feature)).unwrap();

    let failure = fixture.check(None).unwrap_err();
    assert_eq!(failure.code, "linear.link_missing");

    fs::write_text(
        &fixture
            .layout
            .plan_dir(&fixture.feature)
            .join("requirements.md"),
        "# Requirements\n\nWritten here.\n",
    )
    .unwrap();
    assert!(fixture.check(Some("not needed")).unwrap().is_empty());
    assert_eq!(fixture.linear.requests(), Vec::<Value>::new());
}

#[test]
fn a_task_someone_else_took_is_told_and_stops_nothing() {
    let fixture = fixture();
    let mut issue = abc("Write a CSV.");
    issue["delegate"] = json!({ "name": "Codex" });
    fixture.linear.set(&issue);

    let warnings = fixture.check(None).unwrap();

    assert_eq!(warnings[0].code, "linear.delegated");
    assert!(warnings[0].is_advisory());
}
