#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::cell::RefCell;
use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};

use super::*;
use crate::action::upgrade::cache::{self, CacheEntry};
use crate::domain::upgrade::{ChannelEnv, Version};
use crate::error::{Failure, WriteHuman};
use crate::infra::proc;
use crate::infra::release::LatestRelease;
use crate::test_support::{utf8_temp_dir, write_executable};

struct Fake(Result<&'static str, &'static str>);

impl LatestRelease for Fake {
    fn latest_location(&self, _timeout: Duration) -> Result<String, Failure> {
        self.0
            .map(str::to_owned)
            .map_err(|code| Failure::failed(code, "offline"))
    }
}

const TAG_13: &str = "https://github.com/mnzsss/ivar/releases/tag/v0.13.0";

fn env() -> ChannelEnv {
    ChannelEnv {
        home: Some(Utf8PathBuf::from("/home/u")),
        ..ChannelEnv::default()
    }
}

fn v(text: &str) -> Version {
    Version::parse(text).unwrap()
}

/// Runs `upgrade_with` against a fake source, recording every command it
/// would have run and answering each with `exit`.
fn run_with(
    source: Fake,
    exe: &str,
    current: &str,
    check: bool,
    exit: Option<i32>,
    cache: Option<Utf8PathBuf>,
) -> (Outcome<UpgradeReport>, Vec<String>) {
    run_probed(source, exe, current, check, exit, cache, &|_| {
        Ok(v("0.13.0"))
    })
}

/// [`run_with`], with `probe` answering for the installed binary.
fn run_probed(
    source: Fake,
    exe: &str,
    current: &str,
    check: bool,
    exit: Option<i32>,
    cache: Option<Utf8PathBuf>,
    probe: &dyn Fn(&Utf8Path) -> Result<Version, String>,
) -> (Outcome<UpgradeReport>, Vec<String>) {
    let ran = RefCell::new(Vec::new());
    let mut runner = |command: &proc::Command| -> Result<Option<i32>, Failure> {
        ran.borrow_mut().push(command.display());
        Ok(exit)
    };
    let outcome = upgrade_with(
        UpgradeDeps {
            source: &source,
            current: v(current),
            exe: Some(Utf8PathBuf::from(exe)),
            env: env(),
            cache,
            now: 1_000,
            run: &mut runner,
            probe,
        },
        &UpgradeInput { check },
    );
    (outcome, ran.into_inner())
}

#[test]
fn an_installer_binary_runs_the_installer_into_its_own_directory() {
    let (outcome, ran) = run_with(
        Fake(Ok(TAG_13)),
        "/home/u/.local/bin/ivar",
        "0.12.0",
        false,
        Some(0),
        None,
    );

    let report = outcome.unwrap().value;
    assert_eq!(report.channel, "installer");
    assert!(matches!(report.action, UpgradeAction::Ran { .. }));
    assert_eq!(ran.len(), 1);
    assert!(ran[0].contains("ivar.run/install"), "{}", ran[0]);
}

#[test]
fn the_installer_command_is_reported_as_a_shell_would_read_it() {
    let (outcome, _) = upgrade_answering(INSTALLER_EXE, Ok("0.13.0"));

    let UpgradeAction::Ran { command } = outcome.unwrap().value.action else {
        panic!("the installer channel runs a command");
    };
    assert_eq!(
        command,
        r#"sh -c 'script=$(curl -fsSL https://ivar.run/install) && printf "%s\n" "$script" | sh'"#
    );
}

#[test]
fn a_cargo_binary_runs_cargo_install() {
    let (outcome, ran) = run_with(
        Fake(Ok(TAG_13)),
        "/home/u/.cargo/bin/ivar",
        "0.12.0",
        false,
        Some(0),
        None,
    );

    assert_eq!(outcome.unwrap().value.channel, "cargo");
    assert_eq!(ran, vec!["cargo install ivar --locked".to_owned()]);
}

#[test]
fn a_system_binary_prints_the_package_manager_command_and_runs_nothing() {
    let (outcome, ran) = run_with(
        Fake(Ok(TAG_13)),
        "/usr/bin/ivar",
        "0.12.0",
        false,
        Some(0),
        None,
    );

    let report = outcome.unwrap().value;
    assert!(ran.is_empty());
    let UpgradeAction::Manual { commands } = report.action else {
        panic!("{report:?}")
    };
    assert!(
        commands.iter().any(|c| c.contains("ivar-bin")),
        "{commands:?}"
    );
}

#[test]
fn already_latest_runs_nothing() {
    let (outcome, ran) = run_with(
        Fake(Ok(TAG_13)),
        "/home/u/.cargo/bin/ivar",
        "0.13.0",
        false,
        Some(0),
        None,
    );

    assert_eq!(outcome.unwrap().value.action, UpgradeAction::UpToDate);
    assert!(ran.is_empty());
}

#[test]
fn check_reports_and_records_without_running_anything() {
    let (_dir, root) = utf8_temp_dir();
    let path = root.join("update-check.json");

    let (outcome, ran) = run_with(
        Fake(Ok(TAG_13)),
        "/home/u/.cargo/bin/ivar",
        "0.12.0",
        true,
        Some(0),
        Some(path.clone()),
    );

    let report = outcome.unwrap().value;
    assert_eq!(report.action, UpgradeAction::Available);
    assert_eq!(report.latest, v("0.13.0"));
    assert!(ran.is_empty());
    assert_eq!(
        cache::read(&path),
        Some(CacheEntry {
            last_checked_at: 1_000,
            latest_version: Some("0.13.0".to_owned())
        })
    );
}

#[test]
fn an_unreachable_release_is_a_failure() {
    let (outcome, ran) = run_with(
        Fake(Err("release.request_failed")),
        "/home/u/.cargo/bin/ivar",
        "0.12.0",
        false,
        Some(0),
        None,
    );

    assert_eq!(outcome.unwrap_err().code, "upgrade.latest_unknown");
    assert!(ran.is_empty());
}

#[test]
fn a_failing_delegated_command_is_a_failure_naming_it() {
    let (outcome, _) = run_with(
        Fake(Ok(TAG_13)),
        "/home/u/.cargo/bin/ivar",
        "0.12.0",
        false,
        Some(101),
        None,
    );

    let failure = outcome.unwrap_err();
    assert_eq!(failure.code, "upgrade.command_failed");
    assert!(
        failure.what.contains("cargo install ivar --locked"),
        "{}",
        failure.what
    );
}

const INSTALLER_EXE: &str = "/home/u/.local/bin/ivar";
const CARGO_EXE: &str = "/home/u/.cargo/bin/ivar";

/// Upgrades `exe` from 0.12.0 with a command that exits zero, against a binary
/// that then answers `answer`. Also returns the paths that were asked.
fn upgrade_answering(
    exe: &str,
    answer: Result<&str, &str>,
) -> (Outcome<UpgradeReport>, Vec<Utf8PathBuf>) {
    let asked = RefCell::new(Vec::new());
    let (outcome, _) = run_probed(
        Fake(Ok(TAG_13)),
        exe,
        "0.12.0",
        false,
        Some(0),
        None,
        &|path| {
            asked.borrow_mut().push(path.to_path_buf());
            answer.map(v).map_err(str::to_owned)
        },
    );
    (outcome, asked.into_inner())
}

#[test]
fn a_binary_still_on_the_old_version_is_not_installed() {
    for exe in [INSTALLER_EXE, CARGO_EXE] {
        let (outcome, _) = upgrade_answering(exe, Ok("0.12.0"));

        let failure = outcome.unwrap_err();
        assert_eq!(failure.code, "upgrade.not_installed", "{exe}");
        for part in [exe, "still reports 0.12.0", "latest release is 0.13.0"] {
            assert!(failure.what.contains(part), "{part}: {}", failure.what);
        }
        let json = serde_json::to_value(&failure).unwrap();
        assert_eq!(json["kind"], "failed");
        assert!(json.to_string().contains("upgrade.retry"), "{json}");
    }
}

#[test]
fn a_binary_that_does_not_answer_is_not_installed_with_the_reason() {
    for exe in [INSTALLER_EXE, CARGO_EXE] {
        let (outcome, _) = upgrade_answering(exe, Err("no answer within 10 seconds"));

        let failure = outcome.unwrap_err();
        assert_eq!(failure.code, "upgrade.not_installed", "{exe}");
        for part in [
            exe,
            "did not report a version: no answer within 10 seconds",
            "0.13.0",
        ] {
            assert!(failure.what.contains(part), "{part}: {}", failure.what);
        }
    }
}

#[test]
fn a_binary_newer_than_the_announced_release_is_a_success() {
    let (outcome, _) = upgrade_answering(CARGO_EXE, Ok("0.14.0"));

    assert!(matches!(
        outcome.unwrap().value.action,
        UpgradeAction::Ran { .. }
    ));
}

#[test]
fn the_version_is_asked_of_the_running_binary() {
    let (_, asked) = upgrade_answering(INSTALLER_EXE, Ok("0.13.0"));

    assert_eq!(asked, vec![Utf8PathBuf::from(INSTALLER_EXE)]);
}

#[test]
fn a_failed_command_asks_the_binary_nothing() {
    let (outcome, _) = run_probed(
        Fake(Ok(TAG_13)),
        CARGO_EXE,
        "0.12.0",
        false,
        Some(101),
        None,
        &|_| panic!("nothing was installed"),
    );

    assert_eq!(outcome.unwrap_err().code, "upgrade.command_failed");
}

#[cfg(unix)]
#[test]
fn the_probe_reads_what_the_binary_answers() {
    let (_dir, root) = utf8_temp_dir();
    let exe = root.join("ivar");
    write_executable(
        &exe,
        "#!/bin/sh\n[ \"$1 $IVAR_NO_UPDATE_CHECK\" = '--version 1' ] && echo 'ivar 0.13.0'\n",
    );

    assert_eq!(probe_version(&exe), Ok(v("0.13.0")));
}

#[cfg(unix)]
#[test]
fn the_probe_says_why_a_binary_did_not_answer() {
    let (_dir, root) = utf8_temp_dir();
    for (name, script, reason) in [
        ("fails", "echo 'ivar 0.13.0'; echo boom >&2; exit 3", "boom"),
        ("garbles", "echo hello", "unexpected output \"hello\""),
    ] {
        let exe = root.join(name);
        write_executable(&exe, &format!("#!/bin/sh\n{script}\n"));

        let error = probe_version(&exe).unwrap_err();
        assert!(error.contains(reason), "{name}: {error}");
    }
    assert!(probe_version(&root.join("missing")).is_err());
}

/// Runs the installer plan's own arguments with `curl` replaced by a fake, and
/// returns the exit code.
#[cfg(unix)]
fn installer_exit_with_curl(curl: &str) -> Option<i32> {
    let (_dir, root) = utf8_temp_dir();
    write_executable(&root.join("curl"), &format!("#!/bin/sh\n{curl}\n"));
    let UpgradePlan::Run { program, args, .. } = upgrade_plan(&Channel::Installer {
        dir: root.join("bin"),
    }) else {
        panic!("the installer channel runs a command");
    };
    let command = proc::Command::new(program)
        .args(args)
        .env("PATH", format!("{root}:/usr/bin:/bin"));
    proc::capture(&command).unwrap().code
}

#[cfg(unix)]
#[test]
fn a_failed_download_fails_the_installer_command() {
    assert_eq!(installer_exit_with_curl("exit 22"), Some(22));
}

#[cfg(unix)]
#[test]
fn a_failing_downloaded_script_fails_the_installer_command() {
    assert_eq!(installer_exit_with_curl("echo 'exit 7'"), Some(7));
}

#[test]
fn the_json_shape_names_the_action() {
    let report = UpgradeReport {
        current: v("0.12.0"),
        latest: v("0.13.0"),
        channel: "cargo",
        action: UpgradeAction::Available,
    };
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["current"], "0.12.0");
    assert_eq!(json["latest"], "0.13.0");
    assert_eq!(json["action"], "available");
}

#[test]
fn the_human_form_of_available_points_at_the_command() {
    let report = UpgradeReport {
        current: v("0.12.0"),
        latest: v("0.13.0"),
        channel: "cargo",
        action: UpgradeAction::Available,
    };
    let mut out = Vec::new();
    report.write_human(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(
        text.contains("0.13.0") && text.contains("0.12.0") && text.contains("ivar upgrade"),
        "{text}"
    );
}
