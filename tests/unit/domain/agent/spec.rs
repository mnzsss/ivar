#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rstest::rstest;
use std::collections::BTreeMap;
use std::time::Duration;

use super::*;

fn base() -> AgentFrontmatter {
    AgentFrontmatter {
        schedule: Some("0 9 * * 1-5".to_owned()),
        tool: Some("claude".to_owned()),
        ..AgentFrontmatter::default()
    }
}

fn env_of(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn a_minimal_agent_defaults_to_read_access_and_thirty_minutes() {
    let spec = AgentSpec::from_parts("nightly", base(), "Summarise open PRs.\n").unwrap();
    assert_eq!(spec.access, Access::Read);
    assert_eq!(spec.timeout, DEFAULT_TIMEOUT);
    assert!(!spec.catchup);
    assert_eq!(
        spec.schedule().unwrap().on_calendar(),
        "Mon,Tue,Wed,Thu,Fri *-*-* 09:00:00"
    );
    assert_eq!(
        spec.launch,
        Launch::Tool {
            tool: Tool::Claude,
            model: None
        }
    );
    assert_eq!(spec.prompt, "Summarise open PRs.\n");
    assert_eq!(spec.feature_name(), "agent-nightly");
}

#[test]
fn catchup_is_carried_into_the_spec() {
    let fm = AgentFrontmatter {
        catchup: true,
        ..base()
    };
    assert!(AgentSpec::from_parts("nightly", fm, "").unwrap().catchup);
}

#[test]
fn image_and_command_override_the_tool() {
    let fm = AgentFrontmatter {
        tool: None,
        image: Some("ghcr.io/me/bot@sha256:abc".to_owned()),
        command: Some(vec!["bot".to_owned(), "--once".to_owned()]),
        ..base()
    };
    let spec = AgentSpec::from_parts("bot", fm, "").unwrap();
    assert!(
        matches!(spec.launch, Launch::Image { ref command, .. } if command == &["bot", "--once"])
    );
}

#[rstest]
#[case::bad_name("Nightly!", base(), "name")]
#[case::no_schedule("a", AgentFrontmatter { schedule: None, ..base() }, "schedule")]
#[case::untranslatable_schedule("a", AgentFrontmatter { schedule: Some("0 0 1 * 1".into()), ..base() }, "schedule")]
#[case::unknown_tool("a", AgentFrontmatter { tool: Some("gemini".into()), ..base() }, "tool")]
#[case::no_tool_no_image("a", AgentFrontmatter { tool: None, ..base() }, "tool")]
#[case::tool_and_image("a", AgentFrontmatter { image: Some("x".into()), command: Some(vec!["y".into()]), ..base() }, "image")]
#[case::image_without_command("a", AgentFrontmatter { tool: None, image: Some("x".into()), ..base() }, "command")]
#[case::domain_with_scheme("a", AgentFrontmatter { network: vec!["https://api.openai.com".into()], ..base() }, "network")]
#[case::bad_secret_name("a", AgentFrontmatter { secrets: vec!["1TOKEN".into()], ..base() }, "secrets")]
#[case::lowercase_secret("a", AgentFrontmatter { secrets: vec!["token".into()], ..base() }, "secrets")]
#[case::domain_with_port("a", AgentFrontmatter { network: vec!["api.openai.com:443".into()], ..base() }, "network")]
#[case::domain_with_path("a", AgentFrontmatter { network: vec!["github.com/org".into()], ..base() }, "network")]
#[case::absolute_workdir("a", AgentFrontmatter { workdir: Some("/etc".into()), ..base() }, "workdir")]
#[case::notify_not_http("a", AgentFrontmatter { notify: Some("ftp://x".into()), ..base() }, "notify")]
#[case::telegram_empty("a", AgentFrontmatter { notify: Some("telegram:".into()), ..base() }, "notify")]
#[case::telegram_word("a", AgentFrontmatter { notify: Some("telegram:abc".into()), ..base() }, "notify")]
#[case::telegram_double_sign("a", AgentFrontmatter { notify: Some("telegram:--1".into()), ..base() }, "notify")]
#[case::telegram_short_channel("a", AgentFrontmatter { notify: Some("telegram:@abc".into()), ..base() }, "notify")]
#[case::telegram_channel_starting_with_a_digit("a", AgentFrontmatter { notify: Some("telegram:@12345".into()), ..base() }, "notify")]
#[case::bad_timeout("a", AgentFrontmatter { timeout: Some("forever".into()), ..base() }, "timeout")]
#[case::escaping_workdir("a", AgentFrontmatter { workdir: Some("../etc".into()), ..base() }, "workdir")]
#[case::feature_without_hall_sync("a", AgentFrontmatter { access: Access::Feature, sync_hall: Some(false), workdir: Some("api".into()), ..base() }, "sync_hall")]
#[case::feature_without_workdir("a", AgentFrontmatter { access: Access::Feature, ..base() }, "workdir")]
#[case::write_on_docker("a", AgentFrontmatter { write: vec!["brand".into()], ..base() }, "write")]
#[case::write_escaping("a", AgentFrontmatter { runtime: Runtime::Host, write: vec!["brand/../..".into()], ..base() }, "write")]
#[case::write_empty("a", AgentFrontmatter { runtime: Runtime::Host, write: vec![String::new()], ..base() }, "write")]
#[case::write_other_users_home("a", AgentFrontmatter { runtime: Runtime::Host, write: vec!["~root/x".into()], ..base() }, "write")]
#[case::env_on_docker("a", AgentFrontmatter { env: env_of(&[("TMPDIR", "/tmp")]), ..base() }, "env")]
#[case::env_lowercase("a", AgentFrontmatter { runtime: Runtime::Host, env: env_of(&[("tmpdir", "/tmp")]), ..base() }, "env")]
#[case::env_path("a", AgentFrontmatter { runtime: Runtime::Host, env: env_of(&[("PATH", "/x")]), ..base() }, "env")]
#[case::env_home("a", AgentFrontmatter { runtime: Runtime::Host, env: env_of(&[("HOME", "/x")]), ..base() }, "env")]
#[case::env_git("a", AgentFrontmatter { runtime: Runtime::Host, env: env_of(&[("GIT_DIR", "/x")]), ..base() }, "env")]
#[case::env_tool_state("a", AgentFrontmatter { runtime: Runtime::Host, env: env_of(&[("CLAUDE_CONFIG_DIR", "/x")]), ..base() }, "env")]
#[case::env_codex_home("a", AgentFrontmatter { runtime: Runtime::Host, env: env_of(&[("CODEX_HOME", "/x")]), ..base() }, "env")]
#[case::env_xdg_data("a", AgentFrontmatter { runtime: Runtime::Host, env: env_of(&[("XDG_DATA_HOME", "/x")]), ..base() }, "env")]
#[case::env_xdg_state("a", AgentFrontmatter { runtime: Runtime::Host, env: env_of(&[("XDG_STATE_HOME", "/x")]), ..base() }, "env")]
#[case::env_xdg_config("a", AgentFrontmatter { runtime: Runtime::Host, env: env_of(&[("XDG_CONFIG_HOME", "/x")]), ..base() }, "env")]
#[case::env_xdg_cache("a", AgentFrontmatter { runtime: Runtime::Host, env: env_of(&[("XDG_CACHE_HOME", "/x")]), ..base() }, "env")]
#[case::env_opencode_config("a", AgentFrontmatter { runtime: Runtime::Host, env: env_of(&[("OPENCODE_CONFIG_CONTENT", "{}")]), ..base() }, "env")]
#[case::env_secret("a", AgentFrontmatter { runtime: Runtime::Host, secrets: vec!["TOKEN".into()], env: env_of(&[("TOKEN", "x")]), ..base() }, "env")]
fn names_the_failing_field(#[case] name: &str, #[case] fm: AgentFrontmatter, #[case] field: &str) {
    let error = AgentSpec::from_parts(name, fm, "").expect_err("invalid");
    assert_eq!(error.field, field, "{}", error.reason);
    assert!(!error.reason.is_empty());
}

#[rstest]
#[case::webhook("https://hooks.example.com/ivar", NotifyTarget::Webhook("https://hooks.example.com/ivar".to_owned()))]
#[case::telegram_user("telegram:123456", NotifyTarget::Telegram { chat_id: "123456".to_owned() })]
#[case::telegram_group("telegram:-1001234567890", NotifyTarget::Telegram { chat_id: "-1001234567890".to_owned() })]
#[case::telegram_channel("telegram:@ivar_runs", NotifyTarget::Telegram { chat_id: "@ivar_runs".to_owned() })]
fn notify_parses_into_its_target(#[case] value: &str, #[case] target: NotifyTarget) {
    let fm = AgentFrontmatter {
        notify: Some(value.to_owned()),
        ..base()
    };
    assert_eq!(
        AgentSpec::from_parts("nightly", fm, "").unwrap().notify,
        Some(target)
    );
}

#[rstest]
#[case::webhook(NotifyTarget::Webhook("https://hooks.example.com/ivar".to_owned()))]
#[case::telegram(NotifyTarget::Telegram { chat_id: "-1001234567890".to_owned() })]
fn notify_display_is_the_frontmatter_value(#[case] target: NotifyTarget) {
    assert_eq!(notify_target(&target.to_string()).unwrap(), target);
}

#[rstest]
#[case("90s", 90)]
#[case("45m", 2700)]
#[case("2h", 7200)]
fn parses_timeouts(#[case] text: &str, #[case] secs: u64) {
    assert_eq!(parse_timeout(text).unwrap(), Duration::from_secs(secs));
}

#[test]
fn refuses_a_timeout_above_a_day() {
    assert!(parse_timeout("25h").unwrap_err().contains("24h"));
}

#[rstest]
#[case::multibyte_unit("2é")]
#[case::empty("")]
#[case::overflow("99999999999999999999h")]
#[case::mul_overflow("18446744073709551615h")]
fn refuses_malformed_timeouts_without_panicking(#[case] text: &str) {
    assert!(parse_timeout(text).is_err());
}

#[test]
fn an_overflowing_timeout_is_an_invalid_field() {
    let fm = AgentFrontmatter {
        timeout: Some("18446744073709551615h".into()),
        ..base()
    };
    assert_eq!(
        AgentSpec::from_parts("a", fm, "").unwrap_err().field,
        "timeout"
    );
}

#[test]
fn runtime_defaults_to_docker_and_accepts_host_with_a_tool() {
    assert_eq!(
        AgentSpec::from_parts("a", base(), "").unwrap().runtime,
        Runtime::Docker
    );
    let host = AgentFrontmatter {
        runtime: Runtime::Host,
        ..base()
    };
    assert_eq!(
        AgentSpec::from_parts("a", host, "").unwrap().runtime,
        Runtime::Host
    );
}

#[rstest]
#[case::host_with_image(AgentFrontmatter { runtime: Runtime::Host, tool: None, image: Some("x".into()), command: Some(vec!["y".into()]), ..base() }, "runtime")]
#[case::host_with_command(AgentFrontmatter { runtime: Runtime::Host, command: Some(vec!["y".into()]), ..base() }, "runtime")]
#[case::host_with_network(AgentFrontmatter { runtime: Runtime::Host, network: vec!["api.anthropic.com".into()], ..base() }, "network")]
fn a_host_runtime_refuses_what_it_cannot_honour(#[case] fm: AgentFrontmatter, #[case] field: &str) {
    let error = AgentSpec::from_parts("a", fm, "").unwrap_err();
    assert_eq!(error.field, field);
    assert!(error.reason.contains("runtime: host"), "{}", error.reason);
}

#[test]
fn a_host_runtime_without_a_tool_names_the_tool_field() {
    let fm = AgentFrontmatter {
        runtime: Runtime::Host,
        tool: None,
        ..base()
    };
    assert_eq!(
        AgentSpec::from_parts("a", fm, "").unwrap_err().field,
        "tool"
    );
}

#[rstest]
#[case::absolute("/srv/out", WritePath::Absolute("/srv/out".into()))]
#[case::home_relative("~/.cache/m", WritePath::Home(".cache/m".into()))]
#[case::home_itself("~", WritePath::Home(Utf8PathBuf::new()))]
#[case::hall_relative("brand/metricas", WritePath::Hall("brand/metricas".into()))]
fn write_parses_each_form(#[case] raw: &str, #[case] expected: WritePath) {
    let fm = AgentFrontmatter {
        runtime: Runtime::Host,
        write: vec![raw.to_owned()],
        ..base()
    };
    assert_eq!(
        AgentSpec::from_parts("nightly", fm, "").unwrap().write,
        vec![expected]
    );
}

#[test]
fn write_resolves_against_home_and_hall() {
    let (home, hall) = (Utf8Path::new("/h"), Utf8Path::new("/hall"));
    assert_eq!(
        WritePath::Home(".cache".into()).resolve(home, hall),
        Utf8PathBuf::from("/h/.cache")
    );
    assert_eq!(
        WritePath::Hall("brand".into()).resolve(home, hall),
        Utf8PathBuf::from("/hall/brand")
    );
    assert_eq!(
        WritePath::Absolute("/srv".into()).resolve(home, hall),
        Utf8PathBuf::from("/srv")
    );
}

#[test]
fn an_agent_without_write_lists_none() {
    assert!(
        AgentSpec::from_parts("nightly", base(), "")
            .unwrap()
            .write
            .is_empty()
    );
}

#[test]
fn a_host_agent_carries_its_env() {
    let pairs = [
        ("TMPDIR", "/tmp"),
        ("XDG_CURRENT_DESKTOP", "KDE"),
        ("_X1", "y"),
    ];
    let fm = AgentFrontmatter {
        runtime: Runtime::Host,
        env: env_of(&pairs),
        ..base()
    };
    assert_eq!(
        AgentSpec::from_parts("nightly", fm, "").unwrap().env,
        env_of(&pairs)
    );
}

#[test]
fn reserved_env_covers_every_variable_a_tool_is_confined_by() {
    for tool in [Tool::Claude, Tool::Codex, Tool::Opencode] {
        let names = tool
            .state_env(Utf8Path::new("/state"))
            .into_iter()
            .chain(tool.env())
            .map(|(name, _)| name);
        for name in names {
            assert!(
                RESERVED_ENV.contains(&name.as_str()),
                "{name} is not reserved"
            );
        }
    }
}

#[test]
fn an_agent_without_env_has_none() {
    assert!(
        AgentSpec::from_parts("nightly", base(), "")
            .unwrap()
            .env
            .is_empty()
    );
}

fn task() -> AgentFrontmatter {
    AgentFrontmatter {
        schedule: None,
        at: Some("2026-11-08T09:00".to_owned()),
        ..base()
    }
}

#[test]
fn an_agent_task_takes_a_local_or_offset_minute() {
    let local = AgentSpec::from_parts("recheck", task(), "Look again.\n").unwrap();
    assert!(local.is_task());
    assert!(local.schedule().is_none());
    assert_eq!(local.at().unwrap().to_string(), "2026-11-08T09:00");
    let offset = AgentFrontmatter {
        at: Some("2026-11-08T09:00-03:00".to_owned()),
        ..task()
    };
    let spec = AgentSpec::from_parts("recheck", offset, "").unwrap();
    assert_eq!(spec.at().unwrap().on_calendar(), "2026-11-08 12:00:00 UTC");
    assert!(
        !AgentSpec::from_parts("nightly", base(), "")
            .unwrap()
            .is_task()
    );
}

#[test]
fn an_agent_task_refuses_relative_times_and_the_wrong_companions() {
    let relative = AgentFrontmatter {
        at: Some("2d".to_owned()),
        ..task()
    };
    let error = AgentSpec::from_parts("recheck", relative, "").unwrap_err();
    assert_eq!(error.field, "at");
    assert!(error.reason.contains("relative"), "{}", error.reason);

    let both = AgentFrontmatter {
        schedule: Some("@daily".to_owned()),
        ..task()
    };
    assert_eq!(
        AgentSpec::from_parts("recheck", both, "")
            .unwrap_err()
            .field,
        "at"
    );

    let catchup = AgentFrontmatter {
        catchup: true,
        ..task()
    };
    assert_eq!(
        AgentSpec::from_parts("recheck", catchup, "")
            .unwrap_err()
            .field,
        "catchup"
    );

    let neither = AgentFrontmatter { at: None, ..task() };
    assert_eq!(
        AgentSpec::from_parts("recheck", neither, "")
            .unwrap_err()
            .field,
        "schedule"
    );
}

#[test]
fn listed_scripts_are_carried_into_the_spec() {
    let fm = AgentFrontmatter {
        scripts: vec![
            ".ivar/scripts/deploy.sh".to_owned(),
            ".ivar/scripts-local/mine.py".to_owned(),
        ],
        ..base()
    };
    assert_eq!(
        AgentSpec::from_parts("nightly", fm, "").unwrap().scripts,
        [".ivar/scripts/deploy.sh", ".ivar/scripts-local/mine.py"]
    );
    assert!(
        AgentSpec::from_parts("nightly", base(), "")
            .unwrap()
            .scripts
            .is_empty()
    );
}

#[rstest]
#[case::empty("")]
#[case::absolute("/etc/hosts")]
#[case::absolute_in_hall("/home/me/hall/.ivar/scripts/a.sh")]
#[case::outside_the_folders("scripts/a.sh")]
#[case::a_neighbour_folder(".ivar/scripts-shared/a.sh")]
#[case::another_ivar_folder(".ivar/secrets/agents.env")]
#[case::the_folder_itself(".ivar/scripts/")]
#[case::the_folder_without_slash(".ivar/scripts")]
#[case::parent_segment(".ivar/scripts/../secrets/agents.env")]
#[case::escaping(".ivar/scripts/../../../etc/passwd")]
#[case::dot_segment(".ivar/scripts/./a.sh")]
#[case::leading_dot_segment("./.ivar/scripts/a.sh")]
#[case::empty_segment(".ivar/scripts//a.sh")]
#[case::backslash(".ivar\\scripts\\a.sh")]
fn a_script_path_that_is_not_a_hall_script_is_refused(#[case] path: &str) {
    let fm = AgentFrontmatter {
        scripts: vec![".ivar/scripts/ok.sh".to_owned(), path.to_owned()],
        ..base()
    };
    let error = AgentSpec::from_parts("nightly", fm, "").unwrap_err();
    assert_eq!(error.field, "scripts", "{path}: {}", error.reason);
    assert!(
        error.reason.contains(&format!("`{path}`")),
        "{}",
        error.reason
    );
}
