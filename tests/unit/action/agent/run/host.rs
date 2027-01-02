use super::*;

const LAUNCHER: &str = "/opt/ivar/bin/ivar";

const FAKE_LAUNCHER: &str = r#"printf '%s\n' "$*" >> "$HOST_FAKE_LOG"
env > "$HOST_FAKE_ENV"
read line || echo "stdin:eof"
[ -n "$HOST_FAKE_GRANDCHILD" ] && { sleep 60 & echo $! > "$HOST_FAKE_GRANDCHILD"; }
[ -n "$HOST_FAKE_REFRESH" ] && { printf '%s' "$HOST_FAKE_REFRESH" > "$CLAUDE_CONFIG_DIR/.credentials.json"; echo '{"hooks":1}' > "$CLAUDE_CONFIG_DIR/settings.json"; }
[ -n "$HOST_FAKE_OUTPUT" ] && printf '%s\n' "$HOST_FAKE_OUTPUT"
[ -n "$HOST_FAKE_STDERR" ] && printf '%s\n' "$HOST_FAKE_STDERR" >&2
[ -n "$HOST_FAKE_MEDITATE_STATUS" ] && printf '%s\n' "$HOST_FAKE_MEDITATE_STATUS" > "$IVAR_MEDITATE_STATUS_FILE"
[ -n "$HOST_FAKE_SLEEP" ] && sleep "$HOST_FAKE_SLEEP"
exit 0
"#;

fn host_deps(home: &Utf8Path, landlock: bool) -> HostDeps {
    HostDeps {
        launcher: Utf8PathBuf::from(LAUNCHER),
        home: home.to_path_buf(),
        parent_env: vec![
            ("PATH".into(), std::env::var("PATH").unwrap()),
            ("HOME".into(), home.to_string()),
            ("SSH_AUTH_SOCK".into(), "/run/user/1000/ssh-agent".into()),
            ("GH_TOKEN".into(), "ghp_leak".into()),
            ("GIT_ASKPASS".into(), "/usr/bin/askpass".into()),
            ("ANTHROPIC_API_KEY".into(), "sk-parent".into()),
        ],
        landlock,
        tool_check: |_, _, _| ToolCheck::Ready,
    }
}

struct HostFake {
    dir: Utf8PathBuf,
    home: Utf8PathBuf,
}

impl HostFake {
    fn new(root: &Utf8Path) -> Self {
        let dir = root.parent().unwrap().join("fake-launcher");
        let home = root.parent().unwrap().join("home");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(
            home.join(".claude/.credentials.json"),
            "{\"token\":\"old\"}",
        )
        .unwrap();
        std::fs::write(home.join(".claude.json"), "{\"oauthAccount\":1}").unwrap();
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        std::fs::write(home.join(".codex/auth.json"), "{\"token\":\"codex\"}").unwrap();
        let opencode = home.join(".local/share/opencode");
        std::fs::create_dir_all(&opencode).unwrap();
        std::fs::write(opencode.join("auth.json"), r#"{"token":"opencode"}"#).unwrap();
        Self { dir, home }
    }

    fn command(&self) -> Command {
        Command::new("sh")
            .args(["-c", FAKE_LAUNCHER, "ivar"])
            .env("HOST_FAKE_LOG", self.dir.join("launcher.log").as_str())
            .env("HOST_FAKE_ENV", self.dir.join("env.txt").as_str())
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }
}

fn run_host(root: &Utf8PathBuf, deps: HostDeps) -> AgentRunReceipt {
    run_named(root, "nightly", deps)
}

fn run_named(root: &Utf8PathBuf, name: &str, deps: HostDeps) -> AgentRunReceipt {
    run_with(
        &Ctx::new(root.clone()),
        RunInput {
            name: name.into(),
            trigger: Trigger::Manual,
        },
        &|| Ok(deps.clone()),
        &|_| true,
    )
    .unwrap()
    .value
}

#[test]
fn a_host_run_launches_the_tool_in_the_sandbox_without_git_credentials() {
    let (_guard, root) = hall_with_agent("runtime: host\ntool: claude\nsecrets: [TOKEN]\n");
    let fake = HostFake::new(&root);
    let _r = redirect_on_this_thread(
        LAUNCHER,
        fake.command()
            .env("HOST_FAKE_OUTPUT", "used hunter2 ok")
            .env("HOST_FAKE_REFRESH", "{\"token\":\"new\"}"),
    );
    let state = root.join(".ivar/agents/state/nightly/claude");

    let receipt = run_host(&root, host_deps(&fake.home, true));
    assert_eq!(receipt.outcome, AgentRunOutcome::Succeeded);
    assert!(
        receipt.output.contains("stdin:eof"),
        "stdin was not /dev/null"
    );
    assert!(receipt.output.contains("used [redacted] ok"));
    assert_eq!(stored(&root, &receipt), receipt);

    let argv = fake.read("launcher.log");
    assert!(argv.starts_with("agent sandbox --write "), "{argv}");
    assert!(argv.contains(&format!("--write {state} ")), "{argv}");
    assert!(
        !argv.contains(fake.home.as_str()),
        "the real home is writable: {argv}"
    );
    assert_eq!(
        std::fs::read_to_string(state.join(".claude.json")).unwrap(),
        "{\"oauthAccount\":1}"
    );
    assert_eq!(
        std::fs::read_to_string(fake.home.join(".claude/.credentials.json")).unwrap(),
        "{\"token\":\"new\"}"
    );
    assert!(!fake.home.join(".claude/settings.json").exists());
    assert!(argv.contains("--write /dev/null"));
    assert!(
        argv.contains(
            "-- claude -p --permission-mode bypassPermissions --output-format json Go.\n"
        )
    );

    let env = fake.read("env.txt");
    assert!(env.contains("GIT_CONFIG_GLOBAL=/dev/null\n"));
    assert!(env.contains("GIT_CONFIG_NOSYSTEM=1\n"));
    assert!(env.contains("TOKEN=hunter2\n"));
    assert!(env.contains(&format!("CLAUDE_CONFIG_DIR={state}\n")));
    for absent in [
        "SSH_AUTH_SOCK",
        "GH_TOKEN",
        "GIT_ASKPASS",
        "ANTHROPIC_API_KEY",
        "sk-parent",
        "OTHER=nope",
    ] {
        assert!(!env.contains(absent), "{absent} reached the host run");
    }
    assert!(!root.join(".ivar/agents/tmp").join(&receipt.run_id).exists());
}

#[test]
fn a_name_alone_does_not_change_host_receipts() {
    let (_guard, root) = hall_with_agent("runtime: host\ntool: codex\n");
    std::fs::rename(
        root.join("agents/nightly.md"),
        root.join("agents/meditate-memory.md"),
    )
    .unwrap();
    let fake = HostFake::new(&root);
    let _r = redirect_on_this_thread(
        LAUNCHER,
        fake.command().env("HOST_FAKE_OUTPUT", "normal output"),
    );
    let receipt = run_named(&root, "meditate-memory", host_deps(&fake.home, true));
    assert_eq!(receipt.outcome, AgentRunOutcome::Succeeded);
    assert!(receipt.output.contains("normal output"));
}

#[rstest]
#[case::codex(
    "codex",
    "published",
    "Memory review report published.",
    AgentRunOutcome::Succeeded
)]
#[case::opencode(
    "opencode",
    "report-error",
    "BLOCKED: Memory report could not be completed.",
    AgentRunOutcome::Blocked
)]
#[case::missing(
    "codex",
    "",
    "FAILED: Memory review did not provide a valid status.",
    AgentRunOutcome::Failed
)]
#[case::invalid(
    "opencode",
    "published\nprivate report text",
    "FAILED: Memory review did not provide a valid status.",
    AgentRunOutcome::Failed
)]
fn meditate_receipts_only_store_the_final_status(
    #[case] tool: &str,
    #[case] status: &str,
    #[case] expected: &str,
    #[case] outcome: AgentRunOutcome,
) {
    let (_guard, root) = hall_with_agent(&format!(
        "runtime: host\ntool: {tool}\ntimeout: 5s\nenv:\n  IVAR_MEDITATE_RECEIPT: status\n"
    ));
    std::fs::rename(
        root.join("agents/nightly.md"),
        root.join("agents/meditate-memory.md"),
    )
    .unwrap();
    let fake = HostFake::new(&root);
    let _r = redirect_on_this_thread(
        LAUNCHER,
        fake.command()
            .env(
                "HOST_FAKE_OUTPUT",
                r#"{"observations":["private evidence"]}"#,
            )
            .env(
                "HOST_FAKE_STDERR",
                "cat > draft <<EOF\nprivate report text\nEOF",
            )
            .env("HOST_FAKE_MEDITATE_STATUS", status),
    );

    let receipt = run_named(&root, "meditate-memory", host_deps(&fake.home, true));

    assert_eq!(receipt.outcome, outcome);
    assert_eq!(receipt.output, expected);
    assert_eq!(stored(&root, &receipt), receipt);
}

/// See the container twin in `run.rs`: a scheduled-agent run must not reach the
/// memory spool. The tool gets a cleared environment with an isolated state
/// directory, so no `IVAR_*` variable points a hook at the hall, and Landlock
/// grants it no root that holds the spool.
#[test]
fn a_host_run_cannot_reach_the_memory_spool() {
    let (_guard, root) = hall_with_agent("runtime: host\ntool: claude\n");
    let spool = Layout::at(root.clone()).memory_spool_dir();
    std::fs::create_dir_all(&spool).unwrap();
    let fake = HostFake::new(&root);
    let _r = redirect_on_this_thread(LAUNCHER, fake.command());
    let mut deps = host_deps(&fake.home, true);
    for (key, value) in [
        ("IVAR_HALL", root.as_str()),
        ("IVAR_SESSION_ID", "session-1"),
        ("IVAR_FEATURE", "login"),
        ("IVAR_PROVIDER", "claude-code"),
        ("IVAR_SESSION_PATH", root.as_str()),
    ] {
        deps.parent_env.push((key.into(), value.into()));
    }

    let receipt = run_host(&root, deps);

    assert_eq!(receipt.outcome, AgentRunOutcome::Succeeded);
    let env = fake.read("env.txt");
    // Only the update opt-out the run sets itself may carry the prefix.
    assert!(
        !env.replace("IVAR_NO_UPDATE_CHECK=1", "").contains("IVAR_"),
        "an IVAR_ variable reached the run: {env}"
    );
    let argv = fake.read("launcher.log");
    let mut words = argv.split_whitespace();
    let mut roots = 0;
    while let Some(word) = words.next() {
        if word == "--write" {
            roots += 1;
            let granted = Utf8PathBuf::from(words.next().unwrap());
            assert!(
                !spool.starts_with(&granted) && !granted.starts_with(&spool),
                "{granted} is writable and holds or is the spool"
            );
        }
    }
    assert!(roots > 0, "the run granted no write root: {argv}");
}

#[test]
fn a_blocked_host_run_kills_the_tools_whole_process_group() {
    let (_guard, root) = hall_with_agent("runtime: host\ntool: claude\n");
    let fake = HostFake::new(&root);
    let pidfile = fake.dir.join("grandchild.pid");
    let _r = redirect_on_this_thread(
        LAUNCHER,
        fake.command()
            .env("HOST_FAKE_GRANDCHILD", pidfile.as_str())
            .env("HOST_FAKE_OUTPUT", "Waiting: this action requires approval")
            .env("HOST_FAKE_SLEEP", "60"),
    );
    let started = std::time::Instant::now();
    let receipt = run_host(&root, host_deps(&fake.home, true));
    assert_eq!(receipt.outcome, AgentRunOutcome::Blocked);
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
    let pid = std::fs::read_to_string(&pidfile).unwrap();
    assert!(
        crate::test_support::process_is_gone(pid.trim()),
        "grandchild {pid} survived"
    );
}

#[test]
fn an_overrunning_host_run_is_timed_out() {
    let (_guard, root) = hall_with_agent("runtime: host\ntool: claude\ntimeout: 1s\n");
    let fake = HostFake::new(&root);
    let _r = redirect_on_this_thread(LAUNCHER, fake.command().env("HOST_FAKE_SLEEP", "20"));
    let started = std::time::Instant::now();
    let receipt = run_host(&root, host_deps(&fake.home, true));
    assert_eq!(receipt.outcome, AgentRunOutcome::TimedOut);
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
}

#[test]
fn a_host_run_without_landlock_is_a_blocked_receipt_and_launches_nothing() {
    let (_guard, root) = hall_with_agent("runtime: host\ntool: claude\n");
    let fake = HostFake::new(&root);
    let _r = redirect_on_this_thread(LAUNCHER, fake.command());
    let receipt = run_host(&root, host_deps(&fake.home, false));
    assert_eq!(receipt.outcome, AgentRunOutcome::Blocked);
    assert!(receipt.output.contains("Landlock"), "{}", receipt.output);
    assert_eq!(fake.read("launcher.log"), "");
}

#[test]
fn a_host_run_without_landlock_fails_with_the_landlock_code() {
    let (_guard, root) = hall_with_agent("runtime: host\ntool: claude\n");
    let spec = crate::store::agent::load(&Layout::at(root.clone()), "nightly").unwrap();
    let ws = Workspace {
        mounts: Vec::new(),
        workdir: "/workspace".into(),
    };
    let Err(failure) = execute_host(
        &spec,
        &root,
        &root.join("scratch"),
        &root.join("state"),
        &[],
        &ws,
        &host_deps(&root, false),
    ) else {
        panic!("a host run without Landlock must fail");
    };
    assert_eq!(failure.code, "agent.landlock_unavailable");
}

#[test]
fn host_workspace_refuses_a_mount_outside_workspace_or_with_a_path_name() {
    let (_guard, dir) = crate::test_support::utf8_temp_dir();
    for target in [
        "/elsewhere/api",
        "/workspace/a/b",
        "/workspace/..",
        "/workspace/.",
        "/workspace/",
    ] {
        let ws = Workspace {
            mounts: vec![Mount {
                source: "/hall/.ivar/repos/api/main".into(),
                target: target.into(),
                read_only: true,
            }],
            workdir: "/workspace".into(),
        };
        assert!(host_workspace(&dir, &ws).is_err(), "{target} accepted");
        assert!(!dir.join("workspace").exists(), "{target} created the root");
    }
}

#[test]
fn a_host_run_grants_each_write_path() {
    let (_guard, root) = hall_with_agent(
        "runtime: host\ntool: claude\nwrite: [brand/metricas, \"~/.cache/metrics\"]\n",
    );
    let fake = HostFake::new(&root);
    std::fs::create_dir_all(root.join("brand/metricas")).unwrap();
    std::fs::create_dir_all(fake.home.join(".cache/metrics")).unwrap();
    let _r = redirect_on_this_thread(LAUNCHER, fake.command());

    let receipt = run_host(&root, host_deps(&fake.home, true));
    assert_eq!(
        receipt.outcome,
        AgentRunOutcome::Succeeded,
        "{}",
        receipt.output
    );
    let argv = fake.read("launcher.log");
    for dir in [
        root.join("brand/metricas"),
        fake.home.join(".cache/metrics"),
    ] {
        let canonical = std::fs::canonicalize(&dir).unwrap();
        assert!(
            argv.contains(&format!("--write {} ", canonical.display())),
            "{argv}"
        );
    }
}

#[test]
fn a_host_run_grants_the_mcp_token_directory_and_no_other_secrets() {
    let (_guard, root) = hall_with_agent("runtime: host\ntool: claude\n");
    let fake = HostFake::new(&root);
    let _r = redirect_on_this_thread(LAUNCHER, fake.command());

    let receipt = run_host(&root, host_deps(&fake.home, true));

    assert_eq!(
        receipt.outcome,
        AgentRunOutcome::Succeeded,
        "{}",
        receipt.output
    );
    let layout = Layout::at(root.clone());
    // The launcher drops a root that does not exist.
    assert!(layout.mcp_tokens_dir().is_dir());
    let argv = fake.read("launcher.log");
    let words: Vec<&str> = argv.split_whitespace().collect();
    let secrets = layout.secrets_dir();
    // Every granted root that holds the secrets dir or sits inside it.
    let granted: Vec<Utf8PathBuf> = words
        .windows(2)
        .filter(|pair| pair[0] == "--write")
        .map(|pair| Utf8PathBuf::from(pair[1]))
        .filter(|path| path.starts_with(&secrets) || secrets.starts_with(path))
        .collect();
    assert_eq!(granted, [layout.mcp_tokens_dir()], "{argv}");
}

#[test]
fn a_missing_write_path_fails_the_run_before_launching() {
    let (_guard, root) = hall_with_agent("runtime: host\ntool: claude\nwrite: [brand/metricas]\n");
    let fake = HostFake::new(&root);
    let _r = redirect_on_this_thread(LAUNCHER, fake.command());

    let receipt = run_host(&root, host_deps(&fake.home, true));
    assert_eq!(receipt.outcome, AgentRunOutcome::Failed);
    assert!(
        receipt.output.contains("brand/metricas"),
        "{}",
        receipt.output
    );
    assert_eq!(fake.read("launcher.log"), "");
}

#[test]
fn a_host_run_passes_the_agents_env_to_the_tool() {
    let (_guard, root) = hall_with_agent(
        "runtime: host\ntool: claude\nenv:\n  XDG_CURRENT_DESKTOP: KDE\n  TMPDIR: /tmp\n",
    );
    let fake = HostFake::new(&root);
    let _r = redirect_on_this_thread(LAUNCHER, fake.command());

    let receipt = run_host(&root, host_deps(&fake.home, true));
    assert_eq!(
        receipt.outcome,
        AgentRunOutcome::Succeeded,
        "{}",
        receipt.output
    );
    let env = fake.read("env.txt");
    assert!(env.lines().any(|l| l == "XDG_CURRENT_DESKTOP=KDE"), "{env}");
    assert!(env.lines().any(|l| l == "TMPDIR=/tmp"), "{env}");
}

#[test]
fn host_workspace_links_each_mount_and_grants_only_writable_ones() {
    let (_guard, dir) = crate::test_support::utf8_temp_dir();
    let ws = Workspace {
        mounts: vec![
            Mount {
                source: "/hall/.ivar/repos/api/main".into(),
                target: "/workspace/api".into(),
                read_only: true,
            },
            Mount {
                source: "/hall/.ivar/repos/web/agent-x".into(),
                target: "/workspace/web".into(),
                read_only: false,
            },
        ],
        workdir: "/workspace/web/src".into(),
    };
    let (cwd, writable) = host_workspace(&dir, &ws).unwrap();
    assert_eq!(cwd, dir.join("workspace/web/src"));
    assert_eq!(
        writable,
        [Utf8PathBuf::from("/hall/.ivar/repos/web/agent-x")]
    );
    assert_eq!(
        std::fs::read_link(dir.join("workspace/api")).unwrap(),
        std::path::PathBuf::from("/hall/.ivar/repos/api/main")
    );
}

#[path = "host/credentials.rs"]
mod credentials;
#[path = "host/tool_lock.rs"]
mod tool_lock;
#[path = "host/write_roots.rs"]
mod write_roots;
