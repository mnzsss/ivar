#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use assert_cmd::Command;
use predicates::prelude::*;

struct Machine {
    _guard: tempfile::TempDir,
    /// The real path, which is what the output shows: on macOS the temporary
    /// folder is reached through a link.
    home: std::path::PathBuf,
}

impl Machine {
    fn new() -> Self {
        let guard = tempfile::tempdir().unwrap();
        let home = std::fs::canonicalize(guard.path()).unwrap();
        std::fs::write(home.join(".gitconfig"), "[user]\n\tname = ivar tests\n\temail = tests@ivar.invalid\n[commit]\n\tgpgsign = false\n").unwrap();
        Self {
            _guard: guard,
            home,
        }
    }

    fn ivar(&self, args: &[&str]) -> Command {
        let mut command = crate::common::ivar();
        command
            .env("HOME", &self.home)
            .current_dir(&self.home)
            .args(args);
        command
    }

    fn create(&self, id: &str) -> Command {
        self.ivar(&["skill", "create", "-g", id, "--description", "Use it."])
    }

    fn installed(&self, id: &str) -> camino::Utf8PathBuf {
        camino::Utf8PathBuf::from_path_buf(self.home.join(".claude/skills").join(id)).unwrap()
    }
}

#[test]
fn update_and_remove_take_the_global_flag() {
    let machine = Machine::new();
    machine.create("own").assert().success();
    machine.ivar(&["skill", "update", "-g"]).assert().success();
    machine
        .ivar(&["skill", "remove", "-g", "own"])
        .assert()
        .success();
    assert!(!machine.installed("own").exists());
}

#[test]
fn detach_takes_the_global_flag() {
    let machine = Machine::new();
    machine.create("notes").assert().success();
    machine
        .ivar(&["skill", "detach", "-g", "notes"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Nothing to detach"));
}

#[test]
fn init_sets_the_machine_up_and_never_shows_a_credential() {
    let machine = Machine::new();
    machine
        .ivar(&["init", "-g", "--origin", "backup.git"])
        .assert()
        .success()
        .stdout(predicate::str::contains("ivar skill sync -g"));
    let output = machine
        .ivar(&["init", "-g", "--origin", "https://t0k3n@example.com/x.git"])
        .assert()
        .code(2)
        .get_output()
        .stderr
        .clone();
    assert!(!String::from_utf8_lossy(&output).contains("t0k3n"));
}

const SLASHED: &str = "https://ana:pa/ss@git.example.com/ana/skills.git";

fn assert_no_password(output: &std::process::Output) -> String {
    let text = [&output.stdout[..], &output.stderr[..]].concat();
    let text = String::from_utf8_lossy(&text).into_owned();
    for part in ["ana:", "pa/", "ss@"] {
        assert!(!text.contains(part), "{text}");
    }
    text
}

#[test]
fn a_password_with_a_slash_is_refused_and_never_shown() {
    let machine = Machine::new();
    let args = ["init", "-g", "--origin", SLASHED];
    let plain = machine.ivar(&args).assert().code(2);
    assert_no_password(plain.get_output());
    let json = machine.ivar(&args).arg("--json").assert().code(2);
    let text = assert_no_password(json.get_output());
    assert!(text.contains("skill.global.origin_credential"), "{text}");
    assert!(!machine.home.join(".ivar/global/repo/.git").exists());
}

#[test]
fn a_hall_hides_a_password_with_a_slash() {
    let machine = Machine::new();
    let linked = machine
        .ivar(&["init", "hall", "--origin", SLASHED, "--json"])
        .assert()
        .success();
    let text = assert_no_password(linked.get_output());
    assert!(
        text.contains("https://***@git.example.com/ana/skills.git"),
        "{text}"
    );
}

#[test]
fn a_hall_is_still_created_with_one_provider() {
    let machine = Machine::new();
    let output = machine
        .ivar(&["init", "hall", "--provider", "codex", "--provider", "omp"])
        .assert()
        .code(2)
        .get_output()
        .stderr
        .clone();
    let text = String::from_utf8_lossy(&output);
    assert!(text.contains("ivar provider add"));
    assert!(!machine.home.join("hall").exists());
}

#[test]
fn global_json_reports_the_machine_and_its_unlinked_state() {
    let machine = Machine::new();
    let output = machine
        .ivar(&["init", "-g", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let value: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(value["ok"], true);
    assert_eq!(
        value["root"],
        machine.home.join(".ivar/global").to_str().unwrap()
    );
    assert_eq!(value["providers"], serde_json::json!(["claude-code"]));
    assert_eq!(value["origin"], serde_json::Value::Null);
}

#[test]
fn global_provider_flags_replace_the_machine_list() {
    let machine = Machine::new();
    let output = machine
        .ivar(&[
            "init",
            "-g",
            "--provider",
            "codex",
            "--provider",
            "opencode",
            "--json",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let value: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(value["providers"], serde_json::json!(["opencode", "codex"]));
}

#[test]
fn add_takes_the_global_flag() {
    let machine = Machine::new();
    machine
        .ivar(&["skill", "add", "-g", "owner/toolkit", "--repos", "api"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("--repos"));
    assert!(!machine.home.join(".ivar").exists());
}

#[test]
fn a_global_skill_needs_no_hall_and_no_setup() {
    let machine = Machine::new();
    machine
        .create("notes")
        .assert()
        .success()
        .stdout(predicate::str::contains("Created global skill `notes`"));
    assert!(machine.installed("notes").join("SKILL.md").is_file());
}

#[test]
fn a_new_choice_of_agents_moves_the_skills() {
    let machine = Machine::new();
    machine.create("notes").assert().success();
    machine
        .ivar(&["init", "-g", "--provider", "codex"])
        .assert()
        .success();
    assert!(!machine.installed("notes").exists());
    assert!(machine.home.join(".agents/skills/notes/SKILL.md").is_file());
}

#[test]
fn a_global_command_leaves_the_hall_around_it_alone() {
    let machine = Machine::new();
    let hall = machine.home.join("hall");
    machine
        .ivar(&["init", "hall", "--provider", "claude-code"])
        .assert()
        .success();
    let run = |args: &[&str]| {
        machine.ivar(args).current_dir(&hall).assert().success();
    };
    run(&["skill", "create", "-g", "notes", "--description", "Use it."]);
    run(&["skill", "disable", "-g", "notes"]);
    run(&["skill", "enable", "-g", "notes"]);
    for dir in [".ivar/skills", ".ivar/skills-local", ".claude/skills"] {
        assert!(!hall.join(dir).join("notes").exists(), "{dir}");
    }
}

#[test]
fn with_the_flag_the_three_read_global_skills_in_any_folder() {
    let machine = Machine::new();
    machine.create("notes").assert().success();
    for args in [
        vec!["skill", "list", "-g", "--json"],
        vec!["skill", "status", "-g", "--json"],
        vec!["skill", "doctor", "-g", "--json"],
    ] {
        let output = machine
            .ivar(&args)
            .current_dir(&machine.home)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        let value: serde_json::Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(
            value["root"],
            machine.home.join(".ivar/global").to_str().unwrap()
        );
        if args[1] == "doctor" {
            assert!(value["problems"].is_array());
        } else {
            assert_eq!(value["skills"][0]["id"], "notes");
        }
    }
}

#[test]
fn global_list_and_status_do_not_create_a_home_layout() {
    let machine = Machine::new();
    machine
        .ivar(&["skill", "list", "-g"])
        .assert()
        .success()
        .stdout(predicate::str::contains("No global skills"));
    machine
        .ivar(&["skill", "status", "-g"])
        .assert()
        .success()
        .stdout(predicate::str::contains("No global skills"));
    assert!(!machine.home.join(".ivar").exists());
}

#[test]
fn outside_a_hall_reading_shows_global_skills_and_changing_asks_for_the_flag() {
    let machine = Machine::new();
    machine.create("notes").assert().success();
    machine
        .ivar(&["skill", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("notes"));
    machine
        .ivar(&["skill", "status"])
        .assert()
        .success()
        .stdout(predicate::str::contains("notes"));
    machine.ivar(&["skill", "doctor"]).assert().success();
    machine
        .ivar(&["skill", "remove", "notes"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("--global"));
    assert!(machine.installed("notes").join("SKILL.md").is_file());
}

#[test]
fn a_global_only_name_in_a_hall_suggests_the_ready_global_command() {
    let machine = Machine::new();
    machine.create("notes").assert().success();
    let hall = machine.home.join("hall");
    machine
        .ivar(&["init", "hall", "--provider", "claude-code"])
        .assert()
        .success();
    machine
        .ivar(&["skill", "remove", "notes"])
        .current_dir(&hall)
        .assert()
        .code(2)
        .stderr(predicate::str::contains("ivar skill remove -g notes"));
    assert!(machine.installed("notes").join("SKILL.md").is_file());
}

#[test]
fn outside_a_hall_json_reads_use_the_global_shape() {
    let machine = Machine::new();
    machine.create("notes").assert().success();
    for verb in ["list", "status", "doctor"] {
        let output = machine
            .ivar(&["skill", verb, "--json"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        let value: serde_json::Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(
            value["root"],
            machine.home.join(".ivar/global").to_str().unwrap()
        );
    }
}

#[test]
fn every_outside_hall_change_names_global_scope_without_creating_a_hall() {
    let machine = Machine::new();
    for args in [
        vec!["skill", "create", "notes", "--description", "Use it."],
        vec!["skill", "add", "owner/toolkit"],
        vec!["skill", "update", "notes"],
        vec!["skill", "remove", "notes"],
        vec!["skill", "detach", "notes"],
        vec!["skill", "enable", "notes"],
        vec!["skill", "disable", "notes"],
        vec!["skill", "sync"],
    ] {
        machine
            .ivar(&args)
            .assert()
            .code(2)
            .stderr(predicate::str::contains("--global"));
    }
    assert!(!machine.home.join(".ivar").exists());
}

#[test]
fn hall_options_do_not_offer_global_scope() {
    let machine = Machine::new();
    machine
        .ivar(&[
            "skill",
            "create",
            "notes",
            "--description",
            "Use it.",
            "--hall",
        ])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("--global").not());
    machine
        .ivar(&["skill", "add", "owner/toolkit", "--repos", "api"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("--global").not());
}

#[test]
fn update_of_a_global_only_name_warns_with_the_global_command() {
    let machine = Machine::new();
    machine.create("notes").assert().success();
    let hall = machine.home.join("hall");
    machine
        .ivar(&["init", "hall", "--provider", "claude-code"])
        .assert()
        .success();
    machine
        .ivar(&["skill", "update", "notes"])
        .current_dir(&hall)
        .assert()
        .code(1)
        .stderr(predicate::str::contains("ivar skill update -g notes"));
    assert!(machine.installed("notes").join("SKILL.md").is_file());
}

#[test]
fn global_remove_suggestions_are_not_safe_to_run_automatically() {
    let machine = Machine::new();
    machine.create("notes").assert().success();
    let output = machine
        .ivar(&["skill", "remove", "notes", "--json"])
        .assert()
        .code(2)
        .get_output()
        .stdout
        .clone();
    let value: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(value["fix_actions"][1]["safe"], false);
    assert!(value["fix_actions"][1]["command"].is_null());
}

#[test]
fn two_machines_share_their_skills_through_a_repository() {
    let (first, second) = (Machine::new(), Machine::new());
    let root = tempfile::tempdir().unwrap();
    let remote = root.path().join("remote.git");
    let remote = remote.to_str().unwrap();
    let status = std::process::Command::new("git")
        .args(["init", "--quiet", "--bare", "--initial-branch=main", remote])
        .status()
        .unwrap();
    assert!(status.success());
    for (machine, id) in [(&first, "notes"), (&second, "audit")] {
        machine
            .ivar(&["init", "-g", "--origin", remote])
            .assert()
            .success();
        machine.create(id).assert().success();
    }
    let agents = "Agents: claude-code. One that is running may need a new conversation to notice.";
    let sync = |machine: &Machine, expected: String| {
        machine
            .ivar(&["skill", "sync", "-g"])
            .assert()
            .success()
            .stdout(expected);
    };

    sync(&first, format!("Sent to {remote}: notes (added)\n"));
    sync(
        &second,
        format!(
            "Received from {remote}: notes (added)\nSent to {remote}: audit (added)\n{agents}\n"
        ),
    );
    let output = first
        .ivar(&["skill", "sync", "-g", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let value: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(
        value["root"],
        first.home.join(".ivar/global").to_str().unwrap()
    );
    assert_eq!(value["origin"], remote);
    assert_eq!(value["received"], serde_json::json!({"audit": "added"}));
    assert_eq!(value["sent"], serde_json::json!({}));
    assert_eq!(value["providers"], serde_json::json!(["claude-code"]));
    sync(
        &second,
        format!("The global skills here and in {remote} are the same.\n"),
    );
}

#[test]
fn init_help_describes_the_hall_and_then_the_global_level() {
    let output = Machine::new()
        .ivar(&["init", "--help"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8_lossy(&output)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for part in [
        "The provider to record as the hall's sole available (and default) provider. Defaults to `claude-code`. With `--global`, an agent that gets the global skills; repeat it for more than one. The list replaces the one this machine had, and without it nothing changes.",
        "Add an `origin` remote with this URL; implies `--git`. An existing `origin` with a different URL is refused, never overwritten. With `--global`, the git repository that keeps the global skills. This only links it: `ivar skill sync -g` downloads and sends.",
    ] {
        assert!(text.contains(part), "{text}");
    }
}

#[cfg(unix)]
/// Two machines with one remote, where the second has yet to receive the
/// skill `big`. The folder holds the remote.
fn skill_to_receive() -> (Machine, Machine, tempfile::TempDir) {
    let (first, second) = (Machine::new(), Machine::new());
    let root = tempfile::tempdir().unwrap();
    let remote = root.path().join("remote.git");
    let remote = remote.to_str().unwrap();
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .status()
            .unwrap()
            .success()
    };
    assert!(git(&[
        "init",
        "--quiet",
        "--bare",
        "--initial-branch=main",
        remote
    ]));
    for machine in [&first, &second] {
        machine
            .ivar(&["init", "-g", "--origin", remote])
            .assert()
            .success();
    }
    first.create("big").assert().success();
    let skill = |machine: &Machine| machine.home.join(".ivar/global/repo/skills/big");
    for file in ["a.md", "b.md", "c.md", "d.md"] {
        std::fs::write(skill(&first).join(file), file).unwrap();
    }
    first.ivar(&["skill", "sync", "-g"]).assert().success();
    (first, second, root)
}

/// Git in `second` runs `smudge` on each file it writes there, only where
/// `.git` is a folder: the sync first puts the change together in a copy where
/// it is a file.
fn filter_where_files_move(second: &Machine, smudge: &str) {
    let repo = second.home.join(".ivar/global/repo");
    let smudge = format!("if [ -d .git ]; then {smudge}; fi; cat");
    let set = std::process::Command::new("git")
        .args(["config", "filter.test.smudge", &smudge])
        .current_dir(&repo)
        .status()
        .unwrap();
    assert!(set.success());
    std::fs::write(repo.join(".git/info/attributes"), "*.md filter=test\n").unwrap();
}

#[test]
fn a_sync_that_is_interrupted_leaves_no_half_of_a_skill() {
    use std::os::unix::process::CommandExt;
    use std::time::{Duration, Instant};

    let (_first, second, _root) = skill_to_receive();
    let skill = |machine: &Machine| machine.home.join(".ivar/global/repo/skills/big");
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .status()
            .unwrap()
            .success()
    };
    let repo = second.home.join(".ivar/global/repo");
    let repo = repo.to_str().unwrap();
    // A filter that takes its time on each file.
    let started = second.home.join("started");
    filter_where_files_move(&second, &format!(": > '{}'; sleep 0.4", started.display()));

    let mut running = std::process::Command::new(env!("CARGO_BIN_EXE_ivar"))
        .args(["skill", "sync", "-g"])
        .env("IVAR_NO_UPDATE_CHECK", "1")
        .env("HOME", &second.home)
        .env_remove("XDG_CONFIG_HOME")
        .current_dir(&second.home)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .unwrap();
    let wait_for = |what: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !what() {
            assert!(Instant::now() < deadline, "waited too long");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    wait_for(&|| started.exists());
    // What Ctrl-C does: the whole group gets the signal.
    let group = running.id().to_string();
    let killed = std::process::Command::new("sh")
        .args(["-c", "kill -s TERM -- -\"$1\"", "sh", &group])
        .status()
        .unwrap();
    assert!(killed.success());
    assert!(!running.wait().unwrap().success());

    wait_for(&|| git(&["-C", repo, "rev-parse", "--verify", "--quiet", "HEAD"]));
    for file in ["SKILL.md", "a.md", "b.md", "c.md", "d.md"] {
        let text = std::fs::read_to_string(skill(&second).join(file)).unwrap();
        assert!(!text.is_empty(), "{file}");
    }
    second.ivar(&["skill", "sync", "-g"]).assert().success();
}

#[test]
fn a_filter_that_asks_on_the_terminal_does_not_stop_the_sync() {
    use std::time::{Duration, Instant};

    let (_first, second, _root) = skill_to_receive();
    let asked = second.home.join("asked");
    filter_where_files_move(
        &second,
        &format!(
            ": > '{}'; read -r answer 2>/dev/null </dev/tty",
            asked.display()
        ),
    );

    // On a terminal of its own, where nobody types.
    let terminal = portable_pty::native_pty_system()
        .openpty(portable_pty::PtySize::default())
        .unwrap();
    let mut command = portable_pty::CommandBuilder::new(env!("CARGO_BIN_EXE_ivar"));
    command.args(["skill", "sync", "-g"]);
    command.env("IVAR_NO_UPDATE_CHECK", "1");
    command.env("HOME", &second.home);
    command.env_remove("XDG_CONFIG_HOME");
    command.cwd(&second.home);
    let mut running = terminal.slave.spawn_command(command).unwrap();
    drop(terminal.slave);
    let mut output = terminal.master.try_clone_reader().unwrap();
    std::thread::spawn(move || std::io::copy(&mut output, &mut std::io::sink()));

    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(status) = running.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            running.kill().unwrap();
            panic!("the sync stopped at the question");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success());
    assert!(asked.exists());
}
