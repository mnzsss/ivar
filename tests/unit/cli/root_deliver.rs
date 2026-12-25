#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use clap::CommandFactory as _;

#[test]
fn feature_deliver_parses_grouped_metadata_and_preserves_order() {
    let cli = Cli::try_parse_from([
        "ivar",
        "feature",
        "deliver",
        "checkout",
        "--name",
        "feat: global title",
        "--body",
        "global body",
        "--repo",
        "api",
        "--name",
        "feat(api): title",
        "--body",
        "./docs/api.md",
        "--repo",
        "web",
        "--name",
        "feat(web): title",
    ])
    .unwrap();

    match cli.command {
        Command::Feature(FeatureCommand::Deliver(args)) => {
            let input: deliver::DeliverInput = args.into();
            assert_eq!(input.feature, "checkout");
            assert_eq!(
                input.global_metadata,
                deliver::PullRequestMetadata {
                    title: Some("feat: global title".to_owned()),
                    body: Some("global body".to_owned()),
                    draft: None,
                }
            );
            assert_eq!(
                input.repo_overrides,
                vec![
                    deliver::RepoMetadataOverride {
                        repo: "api".to_owned(),
                        metadata: deliver::PullRequestMetadata {
                            title: Some("feat(api): title".to_owned()),
                            body: Some("./docs/api.md".to_owned()),
                            draft: None,
                        },
                    },
                    deliver::RepoMetadataOverride {
                        repo: "web".to_owned(),
                        metadata: deliver::PullRequestMetadata {
                            title: Some("feat(web): title".to_owned()),
                            body: None,
                            draft: None,
                        },
                    },
                ]
            );
        }
        other => panic!("expected feature deliver, got {other:?}"),
    }
}

#[test]
fn feature_deliver_rejects_duplicate_field_in_same_scope() {
    let global_dup = Cli::try_parse_from([
        "ivar", "feature", "deliver", "checkout", "--name", "title 1", "--name", "title 2",
    ]);
    assert!(global_dup.is_err());

    let repo_dup = Cli::try_parse_from([
        "ivar", "feature", "deliver", "checkout", "--repo", "api", "--body", "body 1", "--body",
        "body 2",
    ]);
    assert!(repo_dup.is_err());
}

#[test]
fn feature_deliver_parses_legacy_arguments_without_metadata() {
    let cli = Cli::try_parse_from(["ivar", "feature", "deliver", "checkout", "--preview"]).unwrap();

    match cli.command {
        Command::Feature(FeatureCommand::Deliver(args)) => {
            let input: deliver::DeliverInput = args.into();
            assert_eq!(input.feature, "checkout");
            assert!(input.preview);
            assert_eq!(
                input.global_metadata,
                deliver::PullRequestMetadata::default()
            );
            assert!(input.repo_overrides.is_empty());
        }
        other => panic!("expected feature deliver, got {other:?}"),
    }
}

#[test]
fn feature_deliver_parses_multi_repo_scoped_draft() {
    let cli = Cli::try_parse_from([
        "ivar", "feature", "deliver", "checkout", "--repo", "api", "--draft", "--repo", "web",
        "--draft",
    ])
    .unwrap();

    match cli.command {
        Command::Feature(FeatureCommand::Deliver(args)) => {
            assert_eq!(args.global_metadata.draft, None, "no global draft");
            let [api, web] = args.repo_overrides.as_slice() else {
                panic!("expected two repo groups, got {:?}", args.repo_overrides);
            };
            assert_eq!(api.repo, "api");
            assert_eq!(api.metadata.draft, Some(true));
            assert_eq!(web.repo, "web");
            assert_eq!(web.metadata.draft, Some(true));
        }
        other => panic!("expected Feature(Deliver), got {other:?}"),
    }
}

#[test]
fn feature_deliver_global_and_scoped_draft_mixed() {
    let cli = Cli::try_parse_from([
        "ivar", "feature", "deliver", "checkout", "--draft", "--repo", "api", "--draft",
    ])
    .unwrap();

    match cli.command {
        Command::Feature(FeatureCommand::Deliver(args)) => {
            // The first --draft (global position) applies to all repos not
            // covered by a scoped override.
            assert_eq!(args.global_metadata.draft, Some(true));
            // The second --draft after --repo api is scoped to api only.
            let [api] = args.repo_overrides.as_slice() else {
                panic!("expected one repo group, got {:?}", args.repo_overrides);
            };
            assert_eq!(api.repo, "api");
            assert_eq!(api.metadata.draft, Some(true));
        }
        other => panic!("expected Feature(Deliver), got {other:?}"),
    }
}

#[test]
fn feature_deliver_parses_repeated_only_independently_of_repo_groups() {
    let cli = Cli::try_parse_from([
        "ivar", "feature", "deliver", "checkout", "--only", "api", "--name", "global", "--only",
        "web",
    ])
    .unwrap();

    match cli.command {
        Command::Feature(FeatureCommand::Deliver(args)) => {
            let input: deliver::DeliverInput = args.into();
            assert_eq!(input.only, vec!["api".to_owned(), "web".to_owned()]);
            assert_eq!(input.global_metadata.title.as_deref(), Some("global"));
            assert!(input.repo_overrides.is_empty());
        }
        other => panic!("expected feature deliver, got {other:?}"),
    }
}

fn deliver_long_help() -> String {
    Cli::command()
        .find_subcommand("feature")
        .unwrap()
        .find_subcommand("deliver")
        .unwrap()
        .clone()
        .term_width(100)
        .render_long_help()
        .to_string()
}

#[test]
fn draft_help_documents_scope_and_land_conflict() {
    let stdout = deliver_long_help();
    assert!(
        stdout.contains("--draft"),
        "--draft flag must appear in deliver help: {stdout}"
    );
    assert!(
        stdout.contains("--repo"),
        "--repo flag must appear in deliver help: {stdout}"
    );
    assert!(
        stdout.contains("--land"),
        "--land flag must appear in deliver help: {stdout}"
    );

    let draft_section = find_flag_help(&stdout, "draft");
    assert!(
        draft_section.contains("global") || draft_section.contains("before"),
        "--draft help must describe positional scoping (global before --repo): {draft_section}"
    );
    assert!(
        draft_section.contains("--repo"),
        "--draft help must mention --repo scoping: {draft_section}"
    );
    assert!(
        draft_section.contains("land") || draft_section.contains("--land"),
        "--draft help must mention the --land conflict: {draft_section}"
    );
}

#[test]
fn deliver_help_states_name_and_body_are_fingerprinted() {
    let stdout = deliver_long_help();

    for flag in ["name", "body", "fingerprint"] {
        let section = find_flag_help(&stdout, flag);
        assert!(
            section.contains("fingerprint"),
            "--{flag} help must say it is part of the fingerprint: {section}"
        );
    }
}

fn find_flag_help(help_output: &str, flag_name: &str) -> String {
    let marker = format!("--{flag_name}");
    let lines: Vec<&str> = help_output.lines().collect();
    let mut result = String::new();
    let mut collecting = false;

    for line in &lines {
        let trimmed = line.trim();
        if trimmed.starts_with(&marker) {
            collecting = true;
            result.push_str(trimmed);
            result.push('\n');
            continue;
        }
        if collecting {
            // Stop at the next flag definition or empty section
            if trimmed.starts_with("--") || trimmed.is_empty() {
                break;
            }
            result.push_str(trimmed);
            result.push('\n');
        }
    }
    result
}
