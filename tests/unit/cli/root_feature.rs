#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use clap::CommandFactory as _;
use rstest::rstest;

#[test]
fn execute_status_rejects_history_with_a_specific_run() {
    let error = Cli::try_parse_from([
        "ivar",
        "feature",
        "execute",
        "status",
        "checkout",
        "--history",
        "--run",
        "00000000-0000-0000-0000-000000000001",
    ])
    .unwrap_err();

    assert_eq!(error.kind(), clap::error::ErrorKind::ArgumentConflict);
}

#[test]
fn feature_cleanup_rejects_both_modes() {
    let error = Cli::try_parse_from([
        "ivar",
        "feature",
        "cleanup",
        "checkout",
        "--preview",
        "--record",
        "docs/updates/001-checkout.cleanup.json",
    ])
    .unwrap_err();
    assert_eq!(error.kind(), clap::error::ErrorKind::ArgumentConflict);
}

#[test]
fn feature_create_refuses_base_alongside_parent() {
    let error = Cli::try_parse_from([
        "ivar", "feature", "create", "child", "--parent", "parent", "--base", "main",
    ])
    .unwrap_err();

    assert!(
        error.to_string().contains("cannot be used with"),
        "was: {error}"
    );
}

#[test]
fn feature_create_args_convert_into_create_input_without_change() {
    let args = FeatureCreateArgs {
        issue: None,
        short: false,
        name: "checkout".to_owned(),
        branch: Some("feat/checkout".to_owned()),
        base: Some("develop".to_owned()),
        parent: None,
        via: None,
        strategy: None,
    };

    let input: crate::action::feature::create::CreateInput = args.into();

    assert_eq!(input.name, "checkout");
    assert_eq!(input.branch, Some("feat/checkout".to_owned()));
    assert_eq!(input.base, Some("develop".to_owned()));
    assert_eq!(input.parent, None);
    assert_eq!(input.via, None);
    assert_eq!(input.strategy, None);
}

#[test]
fn feature_reparent_requires_a_parent() {
    let error = Cli::try_parse_from(["ivar", "feature", "reparent", "child"]).unwrap_err();
    assert!(error.to_string().contains("required"), "was: {error}");
}

#[test]
fn feature_reparent_args_convert_into_reparent_input() {
    let args = FeatureReparentArgs {
        child: Some("child".to_owned()),
        parent: "new-parent".to_owned(),
    };

    let input: crate::action::feature::reparent::ReparentInput = args.into();

    assert_eq!(input.child, "child");
    assert_eq!(input.parent, "new-parent");
}

#[test]
fn feature_integrate_args_convert_into_integrate_input() {
    let args = FeatureIntegrateArgs {
        linear: LinearCheckArgs::default(),
        feature: Some("child".to_owned()),
        via: Some("pr".to_owned()),
        strategy: Some("merge".to_owned()),
        name: Some("feat: add checkout tax".to_owned()),
    };

    let input: crate::action::feature::integrate::IntegrateInput = args.into();

    assert_eq!(input.feature, "child");
    assert_eq!(input.via.as_deref(), Some("pr"));
    assert_eq!(input.strategy.as_deref(), Some("merge"));
    assert_eq!(input.name.as_deref(), Some("feat: add checkout tax"));
}

#[test]
fn feature_status_args_convert_into_status_input() {
    let args = FeatureStatusArgs {
        feature: Some("parent".to_owned()),
        recursive: true,
        attention: false,
    };

    let input: crate::action::feature::status::StatusInput = args.into();

    assert_eq!(input.feature, "parent");
    assert!(input.recursive);
}

#[test]
fn there_is_no_feature_policy_configure_subcommand() {
    let names: Vec<String> = Cli::command()
        .find_subcommand_mut("feature")
        .expect("the feature subcommand exists")
        .get_subcommands()
        .map(|subcommand| subcommand.get_name().to_owned())
        .collect();
    for forbidden in ["configure", "policy", "set-policy"] {
        assert!(
            !names.iter().any(|name| name == forbidden),
            "a policy-configure subcommand must not exist: {names:?}"
        );
    }
    assert!(names.iter().any(|name| name == "reparent"));
}

#[test]
fn parse_optional_feature_positionals_omitted_and_supplied() {
    // 1. workspace
    assert!(Cli::try_parse_from(["ivar", "feature", "workspace"]).is_ok());
    assert!(Cli::try_parse_from(["ivar", "feature", "workspace", "feat-a"]).is_ok());

    // 2. integrate
    assert!(Cli::try_parse_from(["ivar", "feature", "integrate"]).is_ok());
    assert!(Cli::try_parse_from(["ivar", "feature", "integrate", "feat-a"]).is_ok());

    // 3. rename (source)
    assert!(Cli::try_parse_from(["ivar", "feature", "rename", "--name", "new-name"]).is_ok());
    assert!(
        Cli::try_parse_from(["ivar", "feature", "rename", "feat-a", "--name", "new-name"]).is_ok()
    );

    // 4. reparent (child)
    assert!(
        Cli::try_parse_from(["ivar", "feature", "reparent", "--parent", "parent-feat"]).is_ok()
    );
    assert!(
        Cli::try_parse_from([
            "ivar",
            "feature",
            "reparent",
            "child-feat",
            "--parent",
            "parent-feat"
        ])
        .is_ok()
    );

    // 5. promote (optional-before-required positional: [feature] <repo>)
    // When 1 positional is supplied, Clap assigns it to repo; feature remains None.
    let parsed =
        Cli::try_parse_from(["ivar", "feature", "promote", "my-repo"]).expect("parse 1 positional");
    if let Command::Feature(FeatureCommand::Promote(args)) = parsed.command {
        assert_eq!(args.feature, None);
        assert_eq!(args.repo, "my-repo");
    } else {
        panic!("wrong variant");
    }
    let parsed = Cli::try_parse_from(["ivar", "feature", "promote", "feat-a", "my-repo"])
        .expect("parse 2 positionals");
    if let Command::Feature(FeatureCommand::Promote(args)) = parsed.command {
        assert_eq!(args.feature, Some("feat-a".to_owned()));
        assert_eq!(args.repo, "my-repo");
    } else {
        panic!("wrong variant");
    }

    // 6. demote (optional-before-required positional: [feature] <repo>)
    let parsed =
        Cli::try_parse_from(["ivar", "feature", "demote", "my-repo"]).expect("parse 1 positional");
    if let Command::Feature(FeatureCommand::Demote(args)) = parsed.command {
        assert_eq!(args.feature, None);
        assert_eq!(args.repo, "my-repo");
    } else {
        panic!("wrong variant");
    }
    let parsed = Cli::try_parse_from(["ivar", "feature", "demote", "feat-a", "my-repo"])
        .expect("parse 2 positionals");
    if let Command::Feature(FeatureCommand::Demote(args)) = parsed.command {
        assert_eq!(args.feature, Some("feat-a".to_owned()));
        assert_eq!(args.repo, "my-repo");
    } else {
        panic!("wrong variant");
    }

    // 7. status
    assert!(Cli::try_parse_from(["ivar", "feature", "status"]).is_ok());
    assert!(Cli::try_parse_from(["ivar", "feature", "status", "feat-a"]).is_ok());

    // 8. deliver
    assert!(Cli::try_parse_from(["ivar", "feature", "deliver"]).is_ok());
    assert!(Cli::try_parse_from(["ivar", "feature", "deliver", "feat-a"]).is_ok());

    // 9. view
    assert!(Cli::try_parse_from(["ivar", "feature", "view"]).is_ok());
    assert!(Cli::try_parse_from(["ivar", "feature", "view", "feat-a"]).is_ok());

    // 10. execute start
    assert!(
        Cli::try_parse_from(["ivar", "feature", "execute", "start", "--plan", "plan.md"]).is_ok()
    );
    assert!(
        Cli::try_parse_from([
            "ivar", "feature", "execute", "start", "feat-a", "--plan", "plan.md"
        ])
        .is_ok()
    );

    // 11. execute finish
    assert!(
        Cli::try_parse_from([
            "ivar",
            "feature",
            "execute",
            "finish",
            "--plan",
            "plan.md",
            "--report-json",
            "{}",
            "--outcome",
            "succeeded"
        ])
        .is_ok()
    );
    assert!(
        Cli::try_parse_from([
            "ivar",
            "feature",
            "execute",
            "finish",
            "feat-a",
            "--plan",
            "plan.md",
            "--report-json",
            "{}",
            "--outcome",
            "succeeded"
        ])
        .is_ok()
    );

    // 12. execute status
    assert!(Cli::try_parse_from(["ivar", "feature", "execute", "status"]).is_ok());
    assert!(Cli::try_parse_from(["ivar", "feature", "execute", "status", "feat-a"]).is_ok());

    // 13. execute accept-revision
    assert!(
        Cli::try_parse_from([
            "ivar",
            "feature",
            "execute",
            "accept-revision",
            "--plan",
            "plan.md"
        ])
        .is_ok()
    );
    assert!(
        Cli::try_parse_from([
            "ivar",
            "feature",
            "execute",
            "accept-revision",
            "feat-a",
            "--plan",
            "plan.md"
        ])
        .is_ok()
    );

    // 14. plan create
    assert!(Cli::try_parse_from(["ivar", "plan", "create"]).is_ok());
    assert!(Cli::try_parse_from(["ivar", "plan", "create", "feat-a"]).is_ok());

    // 15. plan show (optional-before-required positional: [feature] <artifact>)
    let parsed = Cli::try_parse_from(["ivar", "plan", "show", "plan"]).expect("parse 1 positional");
    if let Command::Plan(PlanCommand::Show(args)) = parsed.command {
        assert_eq!(args.feature, None);
    } else {
        panic!("wrong variant");
    }
    let parsed = Cli::try_parse_from(["ivar", "plan", "show", "feat-a", "plan"])
        .expect("parse 2 positionals");
    if let Command::Plan(PlanCommand::Show(args)) = parsed.command {
        assert_eq!(args.feature, Some("feat-a".to_owned()));
    } else {
        panic!("wrong variant");
    }

    // 16. plan approve (optional-before-required positional: [feature] <gate>)
    let parsed = Cli::try_parse_from(["ivar", "plan", "approve", "requirements"])
        .expect("parse 1 positional");
    if let Command::Plan(PlanCommand::Approve(args)) = parsed.command {
        assert_eq!(args.feature, None);
        assert_eq!(args.gate, "requirements");
    } else {
        panic!("wrong variant");
    }
    let parsed = Cli::try_parse_from(["ivar", "plan", "approve", "feat-a", "requirements"])
        .expect("parse 2 positionals");
    if let Command::Plan(PlanCommand::Approve(args)) = parsed.command {
        assert_eq!(args.feature, Some("feat-a".to_owned()));
        assert_eq!(args.gate, "requirements");
    } else {
        panic!("wrong variant");
    }

    // 17. plan invalidate (optional-before-required positional: [feature] <gate>)
    let parsed = Cli::try_parse_from(["ivar", "plan", "invalidate", "analysis"])
        .expect("parse 1 positional");
    if let Command::Plan(PlanCommand::Invalidate(args)) = parsed.command {
        assert_eq!(args.feature, None);
        assert_eq!(args.gate, "analysis");
    } else {
        panic!("wrong variant");
    }
    let parsed = Cli::try_parse_from(["ivar", "plan", "invalidate", "feat-a", "analysis"])
        .expect("parse 2 positionals");
    if let Command::Plan(PlanCommand::Invalidate(args)) = parsed.command {
        assert_eq!(args.feature, Some("feat-a".to_owned()));
        assert_eq!(args.gate, "analysis");
    } else {
        panic!("wrong variant");
    }

    // 18. close
    assert!(Cli::try_parse_from(["ivar", "feature", "close", "--outcome", "delivered"]).is_ok());
    assert!(
        Cli::try_parse_from([
            "ivar",
            "feature",
            "close",
            "feat-a",
            "--outcome",
            "delivered"
        ])
        .is_ok()
    );

    // 19. delete
    assert!(Cli::try_parse_from(["ivar", "feature", "delete"]).is_ok());
    assert!(Cli::try_parse_from(["ivar", "feature", "delete", "feat-a"]).is_ok());

    // 20. cleanup
    assert!(Cli::try_parse_from(["ivar", "feature", "cleanup"]).is_ok());
    assert!(Cli::try_parse_from(["ivar", "feature", "cleanup", "feat-a"]).is_ok());

    // 21. rebase
    assert!(Cli::try_parse_from(["ivar", "feature", "rebase"]).is_ok());
    assert!(Cli::try_parse_from(["ivar", "feature", "rebase", "feat-a"]).is_ok());
}

#[rstest]
#[case::keep_conflicts(&["--keep-conflicts"], true)]
#[case::keep_conflicts_with_repo(&["--keep-conflicts", "--repo", "api"], true)]
#[case::keep_conflicts_with_offline(&["--keep-conflicts", "--offline"], true)]
#[case::continue_(&["--continue"], true)]
#[case::continue_with_repo(&["--continue", "--repo", "api"], true)]
#[case::abort(&["--abort"], true)]
#[case::continue_and_abort(&["--continue", "--abort"], false)]
#[case::continue_with_onto(&["--continue", "--onto", "main"], false)]
#[case::continue_with_offline(&["--continue", "--offline"], false)]
#[case::abort_with_onto(&["--abort", "--onto", "main"], false)]
#[case::abort_with_offline(&["--abort", "--offline"], false)]
#[case::keep_conflicts_with_continue(&["--keep-conflicts", "--continue"], false)]
#[case::keep_conflicts_with_abort(&["--keep-conflicts", "--abort"], false)]
#[case::keep_conflicts_with_onto(&["--keep-conflicts", "--onto", "main"], false)]
fn feature_rebase_resume_flags_parse_or_conflict(#[case] flags: &[&str], #[case] ok: bool) {
    let argv = ["ivar", "feature", "rebase", "feat-a"]
        .into_iter()
        .chain(flags.iter().copied());

    assert_eq!(Cli::try_parse_from(argv).is_ok(), ok);
}

#[test]
fn feature_create_remains_required_positional() {
    assert!(Cli::try_parse_from(["ivar", "feature", "create"]).is_err());
    assert!(Cli::try_parse_from(["ivar", "feature", "create", "feat-a"]).is_ok());
}

#[test]
fn execute_finish_print_schema_needs_no_report_or_outcome() {
    match Cli::try_parse_from(["ivar", "feature", "execute", "finish", "--print-schema"])
        .unwrap()
        .command
    {
        Command::Feature(FeatureCommand::Execute(ExecuteCommand::Finish(args))) => {
            assert!(args.print_schema);
            assert_eq!(args.report_json, None);
            assert_eq!(args.outcome, None);
        }
        other => panic!("expected execute finish, got {other:?}"),
    }
    assert!(
        Cli::try_parse_from([
            "ivar",
            "feature",
            "execute",
            "finish",
            "--outcome",
            "succeeded"
        ])
        .is_err(),
        "without --print-schema, --report-json stays required"
    );
}

#[test]
fn execute_finish_help_points_to_print_schema() {
    let mut cli = Cli::command();
    let finish = cli
        .find_subcommand_mut("feature")
        .unwrap()
        .find_subcommand_mut("execute")
        .unwrap()
        .find_subcommand_mut("finish")
        .unwrap();
    let report_help = finish
        .get_arguments()
        .find(|arg| arg.get_id() == "report_json")
        .and_then(|arg| arg.get_help())
        .unwrap()
        .to_string();
    assert!(report_help.contains("--print-schema"), "{report_help}");
    assert!(
        finish
            .render_long_help()
            .to_string()
            .contains("--print-schema")
    );
}

#[test]
fn execute_checkpoint_accepts_wave_zero_and_requires_a_summary() {
    assert!(
        Cli::try_parse_from([
            "ivar",
            "feature",
            "execute",
            "checkpoint",
            "checkout",
            "--wave",
            "2",
            "--summary",
            "wave 2 approved",
        ])
        .is_ok()
    );
    assert!(
        Cli::try_parse_from(["ivar", "feature", "execute", "checkpoint", "--wave", "1"]).is_err()
    );
    assert!(
        Cli::try_parse_from([
            "ivar",
            "feature",
            "execute",
            "checkpoint",
            "--wave",
            "0",
            "--summary",
            "x",
        ])
        .is_ok()
    );
}
