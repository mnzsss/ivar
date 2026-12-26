#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::super::source::{ContextSource, Delivery, Observability, ObservabilityState, Owner};
use super::*;

fn source(class: SourceClass, origin: &str, scope: Scope) -> ContextSource {
    ContextSource::new(
        class,
        origin,
        scope,
        Owner::Project,
        Delivery::OnDemand,
        ObservabilityState::Known(Observability::Exact),
        origin.as_bytes(),
    )
}

fn entry(source: &ContextSource, part: Part, bytes: u64) -> Entry {
    Entry {
        source: source.clone(),
        part,
        bytes,
        tokens: TokenRange {
            min: bytes,
            max: bytes,
        },
    }
}

fn repo(name: &str) -> Scope {
    Scope::Repo(name.to_owned())
}

fn summary(totals: &[RepoTotal]) -> Vec<(&str, usize, u64, u64, u64)> {
    totals
        .iter()
        .map(|t| {
            (
                t.repo.as_str(),
                t.sources,
                t.bytes,
                t.on_demand_bytes,
                t.shared_bytes,
            )
        })
        .collect()
}

#[test]
fn a_shared_file_is_in_the_total_of_each_repo_that_uses_it() {
    let policy = source(SourceClass::Policy, "HALL.md", Scope::Hall);
    let first = source(SourceClass::Instruction, "api/CLAUDE.md", repo("api"));
    let mut second = source(SourceClass::Instruction, "web/CLAUDE.md", repo("web"));
    second.same_file_as = Some(first.id.clone());
    second.derived_from = Some(first.id.clone());
    let skill = source(SourceClass::Skill, "web/review/SKILL.md", repo("web"));

    let totals = by_repo(
        &[
            entry(&policy, Part::Whole, 900),
            entry(&first, Part::Body, 100),
            entry(&second, Part::Body, 100),
            entry(&skill, Part::Catalog, 7),
            entry(&skill, Part::Body, 30),
        ],
        None,
    );

    assert_eq!(
        summary(&totals),
        vec![("web", 2, 7, 130, 100), ("api", 1, 0, 100, 100)]
    );
}

#[test]
fn a_skill_copied_for_two_providers_of_one_repo_counts_once() {
    let first = source(
        SourceClass::Skill,
        "api/.claude/review/SKILL.md",
        repo("api"),
    );
    let copy = source(
        SourceClass::Skill,
        "api/.agents/review/SKILL.md",
        repo("api"),
    )
    .derived_from(first.id.clone());

    let totals = by_repo(
        &[
            entry(&first, Part::Catalog, 7),
            entry(&copy, Part::Catalog, 7),
        ],
        None,
    );

    assert_eq!(summary(&totals), vec![("api", 1, 7, 0, 0)]);
}

#[test]
fn a_class_filter_keeps_files_shared_with_another_class() {
    let skill = source(SourceClass::Skill, "api/review/SKILL.md", repo("api"));
    let mut link = source(SourceClass::External, "~/review/SKILL.md", Scope::User);
    link.same_file_as = Some(skill.id.clone());

    let totals = by_repo(
        &[entry(&skill, Part::Body, 30), entry(&link, Part::Body, 30)],
        Some(SourceClass::Skill),
    );

    assert_eq!(summary(&totals), vec![("api", 1, 0, 30, 30)]);
}
