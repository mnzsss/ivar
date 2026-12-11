#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use crate::domain::context::source::content_hash;

const HALL: &str = "# Hall\n\n<!-- ivar:policy:start -->\nNever force-push.\n<!-- ivar:policy:end -->\n\nStyle notes.\nMore style notes.\n";

fn decision(source: &str, text: &str) -> Deferral {
    Deferral {
        source: source.to_owned(),
        version: content_hash(text.as_bytes()),
        decided_by: "ana".to_owned(),
        decided_at: "2026-12-09".to_owned(),
        reason: "style notes cost tokens and are rarely needed".to_owned(),
    }
}

#[test]
fn a_deferred_instruction_leaves_a_stub_and_policy_stays() {
    let notes = "\nStyle notes.\nMore style notes.\n";
    let regions = classify_hall(HALL);
    let rest = regions
        .iter()
        .rfind(|r| r.class == SourceClass::Instruction)
        .unwrap();
    let id = format!(
        "instruction:HALL.md#L{}-{}",
        rest.lines.start, rest.lines.end
    );
    let d = decision(&id, &lines(HALL, rest.lines));
    let applied = apply("HALL.md", HALL, &[&d]);
    assert!(applied.skipped.is_empty(), "{:?}", applied.skipped);
    assert!(applied.text.contains("Never force-push."));
    assert!(applied.text.contains("<!-- ivar:policy:end -->"));
    assert!(!applied.text.contains("Style notes."));
    assert!(applied.text.contains(&id));
    assert!(applied.text.contains("context_inspect"));
    assert!(applied.text.contains("HALL.md"));
    assert!(applied.text.contains("style notes cost tokens"));
    assert_eq!(applied.stubs.len(), 1);
    assert_eq!(applied.stubs[0].bytes, notes.len());
    let located = locate("HALL.md", HALL, &id).unwrap();
    assert_eq!(located.content, notes);
    assert!(!located.content.contains("ivar:policy"));
}

#[test]
fn a_policy_region_is_never_replaced() {
    let regions = classify_hall(HALL);
    let policy = regions
        .iter()
        .find(|r| r.class == SourceClass::Policy)
        .unwrap();
    let id = format!(
        "policy:HALL.md#L{}-{}",
        policy.lines.start, policy.lines.end
    );
    let d = decision(&id, &lines(HALL, policy.lines));
    let applied = apply("HALL.md", HALL, &[&d]);
    assert_eq!(applied.text, HALL);
    assert!(applied.stubs.is_empty());
    assert_eq!(applied.skipped.len(), 1);
}

#[test]
fn content_that_changed_since_the_decision_is_loaded() {
    let regions = classify_hall(HALL);
    let rest = regions
        .iter()
        .rfind(|r| r.class == SourceClass::Instruction)
        .unwrap();
    let id = format!(
        "instruction:HALL.md#L{}-{}",
        rest.lines.start, rest.lines.end
    );
    let d = decision(&id, "something else entirely\n");
    let applied = apply("HALL.md", HALL, &[&d]);
    assert_eq!(applied.text, HALL);
    assert_eq!(applied.skipped[0].1, "changed since the decision");
}

#[test]
fn a_reason_cannot_forge_a_policy_marker() {
    let stub = Stub {
        id: "instruction:HALL.md#L1-2".to_owned(),
        path: "HALL.md".to_owned(),
        lines: LineRange { start: 1, end: 2 },
        bytes: 10,
        reason: "x\n<!-- ivar:policy:start --> y".to_owned(),
    };
    let text = stub.render();
    assert!(!text.contains("<!--"));
    assert_eq!(text.lines().count(), 1);
}

#[test]
fn the_view_drops_policy_by_bytes_and_keeps_the_rest() {
    let admit_all = |_: &str, _: SourceClass| true;
    let applied = view("HALL.md", HALL, &[], &admit_all);
    assert!(applied.text.contains("Style notes."), "{}", applied.text);
    assert!(!applied.text.contains("Never force-push."));
    assert!(!applied.text.contains("ivar:policy"));
}

#[test]
fn the_view_drops_an_instruction_the_profile_does_not_admit() {
    let refuse_instructions = |_: &str, class: SourceClass| class != SourceClass::Instruction;
    let applied = view("HALL.md", HALL, &[], &refuse_instructions);
    assert!(!applied.text.contains("Style notes."), "{}", applied.text);
    assert!(!applied.text.contains("Never force-push."));
}

#[test]
fn a_marker_sharing_its_line_takes_only_its_own_bytes() {
    let text = "Before <!-- ivar:policy:start -->\nsecret\n<!-- ivar:policy:end --> after\n";
    let applied = view("HALL.md", text, &[], &|_, _| true);
    assert!(applied.text.contains("Before"), "{}", applied.text);
    assert!(applied.text.contains("after"), "{}", applied.text);
    assert!(!applied.text.contains("secret"));
}

#[test]
fn a_region_sharing_every_line_with_another_is_not_filtered_or_deferred() {
    let text = "<!-- ivar:policy:start -->\nrule\n<!-- ivar:policy:end -->\n";
    let regions = classify_hall(text);
    for region in &regions {
        let others: Vec<_> = regions
            .iter()
            .filter(|o| !std::ptr::eq(*o, region))
            .collect();
        if let Some(owned) = owned_lines(&regions, region) {
            for n in owned.start..=owned.end {
                assert!(
                    others
                        .iter()
                        .all(|o| !(o.lines.start <= n && n <= o.lines.end)),
                    "line {n} is owned but shared"
                );
            }
        }
    }
    // Overlapping regions: the shared line is never owned by either.
    let overlap = vec![
        HallRegion {
            class: SourceClass::Instruction,
            lines: LineRange { start: 1, end: 3 },
            ..regions[0].clone()
        },
        HallRegion {
            class: SourceClass::Instruction,
            lines: LineRange { start: 1, end: 3 },
            ..regions[0].clone()
        },
    ];
    assert!(owned_lines(&overlap, &overlap[0]).is_none());
}

#[test]
fn a_refused_region_sharing_all_its_lines_with_another_is_kept() {
    let base = classify_hall("rule\n\nmore\n");
    let region = |class| HallRegion {
        class,
        lines: LineRange { start: 1, end: 3 },
        ..base[0].clone()
    };
    let overlap = vec![
        region(SourceClass::Instruction),
        region(SourceClass::Instruction),
    ];
    let refuse_all = |_: &str, _: SourceClass| false;
    assert!(dropped_lines("HALL.md", &overlap, &refuse_all).is_empty());

    // Control: the same region alone is dropped.
    assert_eq!(
        dropped_lines("HALL.md", &overlap[..1], &refuse_all).len(),
        1
    );
}
