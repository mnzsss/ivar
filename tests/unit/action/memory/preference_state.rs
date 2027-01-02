#![allow(clippy::unwrap_used)]

use super::*;
use crate::test_support::seeded_hall;

const NOW: i64 = 1_800_000_000;
const SHARED: &str = "docs/memory/preference/plan.md";
const DAY: i64 = 86_400;

fn hall() -> (tempfile::TempDir, Layout, Utf8PathBuf) {
    let (guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let dir = preference_state_dir(None, &layout);
    (guard, layout, dir)
}

fn page(layout: &Layout, rel: &str, front: &str, body: &str) {
    let path = layout.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, format!("---\n{front}\n---\n{body}\n")).unwrap();
}

fn call(layout: &Layout, dir: &Utf8Path, agent: &str) -> Option<String> {
    take_notice(layout, dir, agent, &[], true, NOW)
}

fn lines(notice: Option<String>) -> Vec<String> {
    notice
        .unwrap_or_default()
        .lines()
        .skip(1)
        .map(str::to_owned)
        .collect()
}

#[test]
fn an_oversized_preference_is_ignored_until_it_fits() {
    let (_guard, layout, dir) = hall();
    let oversized =
        "x".repeat(usize::try_from(crate::domain::memory_page::MAX_SHARED_PAGE_BYTES).unwrap());
    record_baseline(&layout, &dir, "a", NOW);
    page(&layout, SHARED, "title: Plan", &oversized);
    assert_eq!(call(&layout, &dir, "a"), None);

    page(&layout, SHARED, "title: Plan", "Plan first.");
    assert_eq!(
        lines(call(&layout, &dir, "a")),
        ["new: Plan (shared): Plan first."]
    );
}

#[test]
fn each_change_is_told_once_to_each_agent() {
    let (_guard, layout, dir) = hall();
    page(&layout, SHARED, "title: Plan", "Plan first.");
    record_baseline(&layout, &dir, "a", NOW);
    record_baseline(&layout, &dir, "b", NOW);
    assert_eq!(call(&layout, &dir, "a"), None);
    page(&layout, SHARED, "title: Plan", "Plan in issues.");
    page(
        &layout,
        "docs/memory/preference/team.md",
        "title: Team\nrequired: true",
        "Sign commits.",
    );
    let wanted = [
        "new: Team (shared, required): Sign commits.",
        "changed: Plan (shared): Plan in issues.",
    ];
    let first = call(&layout, &dir, "a").unwrap();
    assert!(first.starts_with(CHANGED_HEADER), "{first}");
    assert_eq!(lines(Some(first)), wanted);
    assert_eq!(call(&layout, &dir, "a"), None);
    assert_eq!(lines(call(&layout, &dir, "b")), wanted);
}

#[test]
fn a_deleted_page_and_an_expired_one_are_both_removed() {
    let (_guard, layout, dir) = hall();
    page(&layout, SHARED, "title: Plan", "Plan first.");
    page(
        &layout,
        "docs/memory/preference/soon.md",
        "title: Soon\nexpires_at: 2027-01-15T08:00:10Z",
        "Until then.",
    );
    record_baseline(&layout, &dir, "a", NOW);
    std::fs::remove_file(layout.root().join(SHARED)).unwrap();
    let later = take_notice(&layout, &dir, "a", &[], true, NOW + 10);
    assert_eq!(
        lines(later),
        [
            "removed: docs/memory/preference/plan.md",
            "removed: docs/memory/preference/soon.md"
        ]
    );
}

#[test]
fn an_agent_seen_for_the_first_time_is_told_nothing() {
    let (_guard, layout, dir) = hall();
    page(&layout, SHARED, "title: Plan", "Plan first.");
    assert_eq!(call(&layout, &dir, "subagent"), None);
    page(&layout, SHARED, "title: Plan", "Plan in issues.");
    assert_eq!(
        lines(call(&layout, &dir, "subagent")),
        ["changed: Plan (shared): Plan in issues."]
    );
}

#[test]
fn a_call_that_carries_something_else_leaves_the_notice_for_the_next() {
    let (_guard, layout, dir) = hall();
    record_baseline(&layout, &dir, "a", NOW);
    page(&layout, SHARED, "title: Plan", "Plan first.");
    assert_eq!(take_notice(&layout, &dir, "a", &[], false, NOW), None);
    assert_eq!(
        lines(call(&layout, &dir, "a")),
        ["new: Plan (shared): Plan first."]
    );
}

#[test]
fn only_the_exact_completed_version_is_suppressed() {
    let (_guard, layout, dir) = hall();
    for agent in ["writer", "other", "racing"] {
        record_baseline(&layout, &dir, agent, NOW);
    }
    page(&layout, SHARED, "title: Plan", "Plan first.");
    let written = local_hash(&layout, SHARED).unwrap().unwrap();
    let version = || {
        NoticeMode::Preview(Some(CompletedWrite {
            path: SHARED,
            hash: Some(&written),
        }))
    };
    let pending = preference_notice(&layout, &dir, "writer", version(), NOW).unwrap();
    assert_eq!(pending.text, None);
    preference_notice(
        &layout,
        &dir,
        "writer",
        NoticeMode::Acknowledge(pending.snapshot),
        NOW,
    );
    assert_eq!(call(&layout, &dir, "writer"), None);
    assert_eq!(
        lines(call(&layout, &dir, "other")),
        ["new: Plan (shared): Plan first."]
    );

    page(&layout, SHARED, "title: Plan", "Plan in issues.");
    let pending = preference_notice(&layout, &dir, "racing", version(), NOW).unwrap();
    assert_eq!(lines(pending.text), ["new: Plan (shared): Plan in issues."]);
}

#[test]
fn a_preview_is_retried_until_acknowledged_and_newer_edits_stay_pending() {
    let (_guard, layout, dir) = hall();
    record_baseline(&layout, &dir, "a", NOW);
    page(&layout, SHARED, "title: Plan", "Plan first.");
    let preview = || preference_notice(&layout, &dir, "a", NoticeMode::Preview(None), NOW).unwrap();
    let first = preview();
    assert_eq!(
        lines(first.text.clone()),
        ["new: Plan (shared): Plan first."]
    );
    assert_eq!(preview().text, first.text);

    page(&layout, SHARED, "title: Plan", "Plan in issues.");
    preference_notice(
        &layout,
        &dir,
        "a",
        NoticeMode::Acknowledge(first.snapshot),
        NOW,
    );
    assert_eq!(
        lines(call(&layout, &dir, "a")),
        ["changed: Plan (shared): Plan in issues."]
    );
    assert_eq!(call(&layout, &dir, "a"), None);
}

#[test]
fn an_agent_is_not_told_of_its_own_change() {
    let (_guard, layout, dir) = hall();
    for key in ["writer", "other"] {
        record_baseline(&layout, &dir, key, NOW);
    }
    let own = [SHARED.to_owned()];
    assert_eq!(take_notice(&layout, &dir, "writer", &own, false, NOW), None);
    page(&layout, SHARED, "title: Plan", "Plan first.");
    assert_eq!(call(&layout, &dir, "writer"), None);
    assert_eq!(
        lines(call(&layout, &dir, "other")),
        ["new: Plan (shared): Plan first."]
    );

    page(&layout, SHARED, "title: Plan", "Plan in issues.");
    for key in ["writer", "other"] {
        assert_eq!(
            lines(call(&layout, &dir, key)),
            ["changed: Plan (shared): Plan in issues."]
        );
    }
}

#[test]
fn a_write_that_never_happened_stops_hiding_changes_after_ten_minutes() {
    let (_guard, layout, dir) = hall();
    let own = [SHARED.to_owned()];
    assert_eq!(take_notice(&layout, &dir, "a", &own, true, NOW), None);
    page(&layout, SHARED, "title: Plan", "Plan first.");
    let notice = take_notice(&layout, &dir, "a", &[], true, NOW + 600);
    assert_eq!(lines(notice), ["new: Plan (shared): Plan first."]);
}

#[test]
fn a_notice_shows_five_changes_and_counts_the_rest() {
    let (_guard, layout, dir) = hall();
    record_baseline(&layout, &dir, "a", NOW);
    let long = "x".repeat(400);
    for n in 0..7 {
        page(
            &layout,
            &format!("docs/memory/preference/p{n}.md"),
            &format!("title: {long}\nrepos: [{long}]"),
            &long,
        );
    }
    let notice = call(&layout, &dir, "a").unwrap();
    assert_eq!(notice.lines().count(), 7, "{notice}");
    assert!(
        notice.ends_with("+2: memory_query with kind [\"preference\"]"),
        "{notice}"
    );
    assert!(notice.chars().count() < 4_000, "{}", notice.chars().count());
}

#[test]
fn a_state_that_cannot_be_read_or_written_costs_only_the_notice() {
    let (_guard, layout, dir) = hall();
    record_baseline(&layout, &dir, "a", NOW);
    std::fs::write(dir.join("agents/a.json"), "not json").unwrap();
    page(&layout, SHARED, "title: Plan", "Plan first.");
    assert_eq!(call(&layout, &dir, "a"), None);
    let blocked = layout.root().join("blocked");
    std::fs::write(&blocked, "a file where the directory goes").unwrap();
    assert_eq!(call(&layout, &blocked, "a"), None);
}

#[test]
fn an_agent_state_older_than_a_week_is_removed_when_a_new_agent_appears() {
    let (_guard, layout, dir) = hall();
    record_baseline(&layout, &dir, "old", NOW - 8 * DAY);
    std::fs::write(dir.join("agents/old.lock"), "").unwrap();
    record_baseline(&layout, &dir, "recent", NOW - 6 * DAY);
    call(&layout, &dir, "new");
    assert!(!dir.join("agents/old.json").exists());
    assert!(!dir.join("agents/old.lock").exists());
    assert!(dir.join("agents/recent.json").exists());
}

#[test]
fn a_quiet_agent_that_still_works_keeps_its_state() {
    let (_guard, layout, dir) = hall();
    record_baseline(&layout, &dir, "quiet", NOW - 6 * DAY);
    assert_eq!(call(&layout, &dir, "quiet"), None);
    take_notice(&layout, &dir, "new", &[], true, NOW + 2 * DAY);
    assert!(dir.join("agents/quiet.json").exists());
}
