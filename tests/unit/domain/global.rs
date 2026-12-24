#![allow(clippy::unwrap_used, clippy::expect_used)]

use rstest::rstest;

use super::*;
use crate::domain::skill::ExternalRef;

const ROOT: &str = "/home/me/.ivar/global";

fn link(target: &str) -> Found {
    Found::Link(Utf8PathBuf::from(target))
}

fn plan(wanted: &[(&str, Wanted)], found: &[(&str, Found)]) -> LinkPlan {
    let named = |name: &str| name.to_owned();
    plan_links(
        Utf8Path::new(ROOT),
        &wanted.iter().map(|(n, w)| (named(n), w.clone())).collect(),
        &found.iter().map(|(n, f)| (named(n), f.clone())).collect(),
    )
}

fn at(target: &str) -> Wanted {
    Wanted::Link(Utf8PathBuf::from(target))
}

const NOTES: &str = "/home/me/.ivar/global/repo/skills/notes";

#[rstest]
#[case::missing(&[], Some(LinkStep::Link { name: "notes".into(), target: NOTES.into() }))]
#[case::in_place(&[("notes", link(NOTES))], None)]
#[case::on_another_version(
    &[("notes", link("/home/me/.ivar/global/downloads/notes/old"))],
    Some(LinkStep::Link { name: "notes".into(), target: NOTES.into() })
)]
fn a_skill_ends_up_linked_to_its_content(
    #[case] found: &[(&str, Found)],
    #[case] expected: Option<LinkStep>,
) {
    let plan = plan(&[("notes", at(NOTES))], found);

    assert_eq!(plan.steps, expected.into_iter().collect::<Vec<_>>());
    assert_eq!(plan.taken, [""; 0]);
}

#[rstest]
#[case::a_folder(Found::Other)]
#[case::a_link_elsewhere(link("/home/me/.other/skills/notes"))]
#[case::a_link_beside_the_root(link("/home/me/.ivar/global-backup/repo/skills/notes"))]
fn what_ivar_did_not_install_stays_and_is_reported(#[case] entry: Found) {
    let plan = plan(&[("notes", at(NOTES))], &[("notes", entry)]);

    assert_eq!(plan.steps, []);
    assert_eq!(plan.taken, ["notes"]);
}

#[test]
fn a_link_ivar_made_for_a_skill_that_is_gone_is_removed_and_nothing_else_is() {
    let plan = plan(
        &[],
        &[
            ("gone", link("/home/me/.ivar/global/repo/skills/gone")),
            ("theirs", link("/opt/skills/theirs")),
            ("folder", Found::Other),
        ],
    );

    assert_eq!(
        plan,
        LinkPlan {
            steps: vec![LinkStep::Unlink {
                name: "gone".into()
            }],
            taken: Vec::new(),
        }
    );
}

#[rstest]
#[case::installed(&[("notes", link("/home/me/.ivar/global/downloads/notes/old"))])]
#[case::not_installed(&[])]
fn a_version_that_is_not_here_leaves_what_is_installed(#[case] found: &[(&str, Found)]) {
    let plan = plan(&[("notes", Wanted::AsItIs)], found);

    assert_eq!(plan, LinkPlan::default());
}

#[rstest]
#[case::no_commit(None, None)]
#[case::a_path(Some("../../../../../../.ssh"), None)]
#[case::a_commit(
    Some("0123456789abcdef0123456789abcdef01234567"),
    Some("0123456789abcdef0123456789abcdef01234567")
)]
fn a_pointer_names_a_commit_only_when_it_is_a_whole_one(
    #[case] sha: Option<&str>,
    #[case] expected: Option<&str>,
) {
    let skill = GlobalSkill {
        id: RepoName::new("lint").unwrap(),
        description: None,
        source: Source::External(ExternalRef {
            repo: "acme/toolkit".to_owned(),
            path: "skills/lint".to_owned(),
            git_ref: "HEAD".to_owned(),
            sha: sha.map(str::to_owned),
            categories: Vec::new(),
        }),
    };

    assert_eq!(skill.commit(), expected);
}

#[rstest]
#[case("acme/toolkit", true)]
#[case("acme-inc/my.skills_2", true)]
#[case("acme", false)]
#[case("acme/", false)]
#[case("acme/..", false)]
#[case("acme/toolkit/../../user", false)]
#[case("acme/toolkit?x=1", false)]
#[case("https://github.com/acme/toolkit", false)]
fn only_owner_and_name_are_a_github_repository(#[case] text: &str, #[case] expected: bool) {
    assert_eq!(is_github_repo(text), expected);
}

#[test]
fn a_machine_that_chose_nothing_uses_claude_code() {
    let config = GlobalConfig::default();

    assert_eq!(config.providers, BTreeSet::from([Provider::ClaudeCode]));
    assert_eq!(config.disabled, BTreeSet::new());
}

#[test]
fn same_names_only_matches_case_folded_siblings() {
    let paths = vec![
        "skills/Notes".into(),
        "skills/notes".into(),
        "skills/nope".into(),
        "other/NOTES".into(),
    ];
    assert_eq!(
        same_names(&paths),
        vec![("skills/Notes".into(), "skills/notes".into())]
    );
}

#[test]
fn names_that_only_differ_by_case_are_found_at_every_level() {
    let found = |paths: &[&str]| {
        same_names(&paths.iter().map(Utf8PathBuf::from).collect::<Vec<_>>())
            .into_iter()
            .map(|(first, second)| format!("{first} {second}"))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        found(&[
            "skills/Notes/SKILL.md",
            "skills/notes/SKILL.md",
            "skills/notes/rules.md",
        ]),
        ["skills/Notes skills/notes"]
    );
    assert_eq!(found(&["docs/A.md", "docs/a.md"]), ["docs/A.md docs/a.md"]);
    assert_eq!(found(&["a/x.md", "b/X.md"]), [""; 0]);
    assert_eq!(
        found(&["nOtes", "Notes", "notes/x"]),
        ["Notes nOtes", "nOtes notes"]
    );
}
