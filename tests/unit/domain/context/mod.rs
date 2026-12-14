#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::policy::*;
use super::*;

const P: &str = "<!-- ivar:policy:start -->";
const PE: &str = "<!-- ivar:policy:end -->";
const M: &str = "<!-- ivar:managed:start -->";
const ME: &str = "<!-- ivar:managed:end -->";

fn source(class: SourceClass, owner: Owner) -> ContextSource {
    ContextSource::new(
        class,
        "x.md",
        Scope::Hall,
        owner,
        Delivery::Always,
        ObservabilityState::Known(Observability::Exact),
        b"x",
    )
}

#[test]
fn trust_is_derived_from_class_and_owner() {
    assert_eq!(Trust::derive(SourceClass::Memory, Owner::User), Trust::Data);
    assert_eq!(
        Trust::derive(SourceClass::Injected, Owner::Ivar),
        Trust::Data
    );
    assert_eq!(
        Trust::derive(SourceClass::External, Owner::User),
        Trust::Authoritative
    );
    assert_eq!(
        Trust::derive(SourceClass::External, Owner::Vendor),
        Trust::Data
    );
    assert_eq!(
        Trust::derive(SourceClass::External, Owner::Project),
        Trust::Data
    );
    for class in [
        SourceClass::Policy,
        SourceClass::Instruction,
        SourceClass::Skill,
        SourceClass::ToolSchema,
    ] {
        assert_eq!(Trust::derive(class, Owner::Ivar), Trust::Authoritative);
    }
}

#[test]
fn retrieved_content_is_data_and_never_policy() {
    for class in [
        SourceClass::Memory,
        SourceClass::Injected,
        SourceClass::External,
    ] {
        assert!(!class.may_hold_policy());
        assert!(!class.is_protected());
    }
    assert_eq!(
        source(SourceClass::Memory, Owner::Ivar).trust(),
        Trust::Data
    );
    assert_eq!(
        source(SourceClass::Injected, Owner::Ivar).trust(),
        Trust::Data
    );
}

#[test]
fn no_trimming_path_can_reach_policy() {
    let mut sources: Vec<_> = SourceClass::ALL
        .iter()
        .map(|c| source(*c, Owner::Ivar))
        .collect();
    // An unmarked HALL.md is policy for classification, and so protected.
    for region in classify_hall("# rules\nbe careful\n") {
        let mut s = source(region.class, region.owner);
        s.origin = "HALL.md".into();
        sources.push(s);
    }
    let cuttable = cuttable(&sources);
    assert!(cuttable.iter().all(|s| s.class != SourceClass::Policy));
    assert_eq!(cuttable.len(), sources.len() - 2);
    assert_eq!(
        SourceClass::ALL.iter().filter(|c| c.is_protected()).count(),
        1
    );
}

#[test]
fn id_is_class_and_logical_path_with_a_content_version() {
    let s = source(SourceClass::Skill, Owner::Ivar);
    assert_eq!(s.id.as_str(), "skill:x.md");
    assert_eq!(s.version, content_hash(b"x"));
    assert_eq!(s.version.len(), 64);
}

#[test]
fn usage_is_not_applicable_for_instruction_and_policy() {
    assert_eq!(
        Usage::for_class(SourceClass::Policy).used,
        UsageValue::NotApplicable
    );
    assert_eq!(
        Usage::for_class(SourceClass::Instruction).loaded,
        UsageValue::NotApplicable
    );
    assert_eq!(
        Usage::for_class(SourceClass::Skill).loaded,
        UsageValue::Unknown
    );
}

#[test]
fn a_derived_copy_is_not_counted_twice() {
    let hall = ContextSource::new(
        SourceClass::Instruction,
        "HALL.md",
        Scope::Hall,
        Owner::Project,
        Delivery::Always,
        ObservabilityState::Known(Observability::Exact),
        b"a",
    );
    let copy = ContextSource::new(
        SourceClass::Instruction,
        "view/CLAUDE.md",
        Scope::Hall,
        Owner::Project,
        Delivery::Always,
        ObservabilityState::Unknown {
            reason: "copy".into(),
        },
        b"a",
    )
    .derived_from(hall.id.clone());
    let all = [hall.clone(), copy.clone(), hall];
    let counted = counted(&all);
    assert_eq!(counted.len(), 1);
    assert_eq!(counted[0].origin, "HALL.md");
    // With no canonical source present the copy stands alone.
    assert_eq!(super::counted(&[copy]).len(), 1);
}

#[test]
fn managed_region_is_instruction_owned_by_ivar_and_unmarked_rest_is_policy() {
    let content = format!("# Mine\nrules\n\n{M}\nmanaged\n{ME}\n\nmore\n");
    let regions = classify_hall(&content);
    let managed: Vec<_> = regions.iter().filter(|r| r.owner == Owner::Ivar).collect();
    assert_eq!(managed.len(), 1);
    assert_eq!(managed[0].class, SourceClass::Instruction);
    assert_eq!(managed[0].lines, LineRange { start: 4, end: 6 });
    let rest: Vec<_> = regions.iter().filter(|r| r.owner != Owner::Ivar).collect();
    assert_eq!(rest.len(), 2);
    assert!(
        rest.iter()
            .all(|r| r.class == SourceClass::Policy && !r.explicit)
    );
}

#[test]
fn with_an_explicit_block_the_rest_is_instruction() {
    let content = format!("{P}\nnever\n{PE}\nother\n{M}\nm\n{ME}\n");
    let regions = classify_hall(&content);
    assert_eq!(regions[0].class, SourceClass::Policy);
    assert!(regions[0].explicit);
    assert_eq!(regions[0].lines, LineRange { start: 1, end: 3 });
    assert_eq!(regions[1].class, SourceClass::Instruction);
    assert_eq!(regions[1].owner, Owner::Project);
}

#[test]
fn overlap_classifies_as_policy() {
    let content = format!("{M}\na\n{P}\nb\n{ME}\nc\n{PE}\n");
    let regions = classify_hall(&content);
    assert!(
        regions
            .iter()
            .any(|r| r.class == SourceClass::Policy && r.lines.end == 7)
    );
    assert!(
        regions
            .iter()
            .filter(|r| r.class == SourceClass::Instruction)
            .all(|r| r.lines.end < 3)
    );
}

#[test]
fn layout_problems_name_the_lines() {
    let overlap = format!("{M}\na\n{P}\nb\n{ME}\nc\n{PE}\n");
    assert_eq!(
        validate(&overlap),
        Err(LayoutProblem::Overlap {
            policy: LineRange { start: 3, end: 7 },
            managed: LineRange { start: 1, end: 5 },
        })
    );
    let inside = format!("{P}\n{M}\nx\n{ME}\n{PE}\n");
    assert!(matches!(
        validate(&inside),
        Err(LayoutProblem::Overlap { .. })
    ));
    assert_eq!(
        validate(&format!("a\n{P}\nb\n")),
        Err(LayoutProblem::UnbalancedPolicyStart { line: 2 })
    );
    assert_eq!(
        validate(&format!("a\n\n{PE}\n")),
        Err(LayoutProblem::UnbalancedPolicyEnd { line: 3 })
    );
    assert_eq!(
        validate(&format!("{M}\nx\n")),
        Err(LayoutProblem::UnbalancedManagedStart { line: 1 })
    );
    assert!(validate(&format!("{P}\nx\n{PE}\n{M}\ny\n{ME}\n")).is_ok());
    assert!(validate("plain\n").is_ok());
}

#[test]
fn edit_overlap_is_detected_and_outside_edits_are_not() {
    let content = format!("intro\n{P}\nnever lie\n{PE}\noutro\n");
    assert!(edit_hits_policy(&content, &["never lie"]).is_some());
    assert!(edit_hits_policy(&content, &["intro"]).is_none());
    assert!(edit_hits_policy(&content, &["outro"]).is_none());
    // Spans the marker.
    assert!(edit_hits_policy(&content, &["intro\n<!-- ivar:policy:start -->"]).is_some());
    assert!(edit_hits_policy(&content, &[PE]).is_some());
    assert!(edit_hits_policy(&content, &[""]).is_none());
    // Any occurrence counts.
    let dup = format!("never lie\n{P}\nnever lie\n{PE}\n");
    assert!(edit_hits_policy(&dup, &["never lie"]).is_some());
}

#[test]
fn write_must_keep_every_block_byte_identical() {
    let existing = format!("a\n{P}\nkeep\n{PE}\nb\n");
    assert!(write_drops_policy(&existing, &format!("new\n{P}\nkeep\n{PE}\n")).is_none());
    assert!(write_drops_policy(&existing, &format!("new\n{P}\nkeeP\n{PE}\n")).is_some());
    assert!(write_drops_policy(&existing, "nothing").is_some());
    assert!(write_drops_policy("no blocks", "anything").is_none());
}

fn patch_for(path_lines: &str) -> FilePatch {
    parse_patch(&format!("*** Begin Patch\n{path_lines}\n*** End Patch"))
        .into_iter()
        .next()
        .unwrap()
}

#[test]
fn patch_hunks_inside_a_block_are_hit() {
    let existing = format!("top\n{P}\nrule one\nrule two\n{PE}\nbottom\n");
    let inside = patch_for("*** Update File: HALL.md\n@@\n rule one\n-rule two\n+rule 2");
    assert!(patch_hits_policy(&existing, &inside).is_some());
    let insert = patch_for("*** Update File: HALL.md\n@@\n rule one\n+extra\n rule two");
    assert!(patch_hits_policy(&existing, &insert).is_some());
    let outside =
        patch_for("*** Update File: HALL.md\n@@\n-top\n+head\n <!-- ivar:policy:start -->");
    assert!(patch_hits_policy(&existing, &outside).is_none());
    let after =
        patch_for("*** Update File: HALL.md\n@@\n <!-- ivar:policy:end -->\n+added\n bottom");
    assert!(patch_hits_policy(&existing, &after).is_none());
    let before =
        patch_for("*** Update File: HALL.md\n@@\n top\n+added\n <!-- ivar:policy:start -->");
    assert!(patch_hits_policy(&existing, &before).is_none());
    let del = patch_for("*** Delete File: HALL.md");
    assert!(patch_hits_policy(&existing, &del).is_some());
    let unlocated = patch_for("*** Update File: HALL.md\n@@\n nothing like this\n-rule one");
    assert!(patch_hits_policy(&existing, &unlocated).is_some());
}

#[test]
fn patch_parser_reads_files_and_hunks() {
    let files = parse_patch(
        "*** Begin Patch\n*** Add File: a.md\n+hi\n*** Update File: b.md\n@@\n x\n-y\n+z\n*** Delete File: c.md\n*** End Patch",
    );
    assert_eq!(files.len(), 3);
    assert_eq!(
        files[0].op,
        PatchOp::Add {
            content: "hi\n".into()
        }
    );
    assert!(matches!(files[2].op, PatchOp::Delete));
    let PatchOp::Update { hunks, .. } = &files[1].op else {
        panic!()
    };
    assert_eq!(hunks[0].len(), 3);
}

// -- inventory ------------------------------------------------------------

fn entry(class: SourceClass, origin: &str, part: Part, max: u64) -> Entry {
    Entry {
        source: ContextSource::new(
            class,
            origin,
            Scope::Hall,
            Owner::Project,
            Delivery::Always,
            ObservabilityState::Known(Observability::Inferred),
            origin.as_bytes(),
        ),
        part,
        bytes: max * 4,
        tokens: TokenRange { min: max / 2, max },
    }
}

#[test]
fn by_class_sorts_by_what_loads_up_front_and_keeps_bodies_apart() {
    let entries = vec![
        entry(SourceClass::Instruction, "a.md", Part::Whole, 10),
        entry(SourceClass::Skill, "s/SKILL.md", Part::Catalog, 6),
        entry(SourceClass::Skill, "s/SKILL.md", Part::Body, 20),
    ];

    let totals = by_class(&entries);

    assert_eq!(totals.len(), 2);
    // The body loads on use, so the skill's catalog entry is what ranks it.
    assert_eq!(totals[0].class, SourceClass::Instruction);
    assert_eq!(totals[1].class, SourceClass::Skill);
    assert_eq!(totals[1].sources, 1);
    assert_eq!(totals[1].tokens, TokenRange { min: 3, max: 6 });
    assert_eq!(totals[1].on_demand_tokens, TokenRange { min: 10, max: 20 });
}

#[test]
fn a_derived_copy_is_not_counted_while_its_canonical_source_is_present() {
    let canonical = entry(SourceClass::Instruction, "HALL.md", Part::Whole, 10);
    let mut copy = entry(SourceClass::Instruction, "CLAUDE.md", Part::Whole, 10);
    copy.source = copy.source.derived_from(canonical.source.id.clone());
    let entries = vec![canonical, copy];

    assert_eq!(counted_entries(&entries).len(), 1);
    assert_eq!(by_class(&entries)[0].tokens.max, 10);
}

#[test]
fn a_class_with_nothing_counted_is_left_out() {
    assert!(by_class(&[]).is_empty());
}

// -- snapshots ------------------------------------------------------------

fn record(id: &str, hash: &str) -> Record {
    Record {
        id: id.to_owned(),
        part: "whole".to_owned(),
        class: "policy".to_owned(),
        scope: "hall".to_owned(),
        hash: hash.to_owned(),
        bytes: 4,
        tokens: TokenRange { min: 1, max: 2 },
        basis: "b".to_owned(),
        counted: true,
    }
}

#[test]
fn a_region_that_moved_is_the_same_source_and_changes_only_with_its_content() {
    let before = [
        record("policy:HALL.md#L2-4", "first"),
        record("policy:HALL.md#L10-12", "second"),
    ];
    let after = [
        record("policy:HALL.md#L3-5", "first"),
        record("policy:HALL.md#L11-14", "edited"),
    ];

    let found = diff(&before, &after, |_, _| None);

    assert!(found.added.is_empty() && found.removed.is_empty());
    assert_eq!(found.changed.len(), 1);
    assert_eq!(found.changed[0].before.hash, "second");
}

#[test]
fn a_repo_instruction_file_recorded_whole_is_the_same_source_as_its_body() {
    let repo = |part: &str, hash: &str| Record {
        part: part.to_owned(),
        class: "instruction".to_owned(),
        scope: "repo:api".to_owned(),
        ..record("instruction:api/AGENTS.md", hash)
    };

    let same = diff(&[repo("whole", "one")], &[repo("body", "one")], |_, _| None);
    assert_eq!(same, Diff::default());

    let edited = diff(&[repo("whole", "one")], &[repo("body", "two")], |_, _| None);
    assert!(edited.added.is_empty() && edited.removed.is_empty());
    assert_eq!(edited.changed.len(), 1);
}

// -- pricing --------------------------------------------------------------

#[test]
fn a_cost_needs_a_known_model_and_prices_each_kind_of_token() {
    let mut request = usage::Request {
        model: Some("claude-sonnet-5-5-20260101".to_owned()),
        input: 3_000_000,
        cache_read: Some(1_000_000),
        cache_write: Some(1_000_000),
        cache_write_1h: Some(1_000_000),
        output: 1_000_000,
        ..usage::Request::default()
    };
    // fresh 2 + read 0.10 + 1h write 4 + output 10
    assert!((pricing::cost(&request).unwrap() - 16.10).abs() < 1e-9);

    request.model = Some("claude-sonnet-5-9".to_owned());
    assert_eq!(pricing::cost(&request), None);
}

#[test]
fn the_price_table_goes_stale_after_ninety_days() {
    let written = crate::domain::session::epoch_secs_from_rfc3339(&format!(
        "{}T00:00:00Z",
        pricing::PRICING_VERSION
    ))
    .unwrap();

    assert!(!pricing::is_stale(written + 90 * 86_400));
    assert!(pricing::is_stale(written + 91 * 86_400));
}

#[test]
fn a_root_file_holds_each_policy_block_once_and_the_pointer() {
    use super::root_file::*;
    let hall = format!("Loose.\n\n{P}\nOne.\n{PE}\n\nMore loose.\n\n{P}\nTwo.\n{PE}\n");
    let RootFile::Generated(file) = root_file(&hall) else {
        panic!("a policy block calls for a generated file");
    };
    assert!(is_generated(&file));
    assert_eq!(file.matches("One.").count(), 1);
    assert_eq!(file.matches("Two.").count(), 1);
    assert!(!file.contains("loose"));
    assert!(file.trim_end().ends_with(POINTER));
}

#[test]
fn a_hall_without_a_block_keeps_the_full_file_and_broken_markers_leave_it_alone() {
    use super::root_file::*;
    assert_eq!(root_file("All of it.\n"), RootFile::Full);
    assert_eq!(
        root_file(&format!("{P}\nunterminated\n")),
        RootFile::Invalid
    );
}
