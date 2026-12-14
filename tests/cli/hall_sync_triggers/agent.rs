//! `ivar agent run` as a hall sync trigger.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use super::*;
use crate::common::write_executable;

struct AgentHall {
    _guard: tempfile::TempDir,
    root: Utf8PathBuf,
    remote: Utf8PathBuf,
    home: Utf8PathBuf,
    bin: Utf8PathBuf,
}

/// A hall with a host agent `nightly` that may write `reports/memory-health`
/// and a directory outside the hall, and a `claude` that writes into both
/// and exits with `exit`.
fn agent_hall(exit: i32, switch: Switch) -> AgentHall {
    let (guard, root, remote) = hall_with_remote();
    let base = root.parent().unwrap().to_owned();
    let (home, bin, elsewhere) = (base.join("home"), base.join("bin"), base.join("elsewhere"));
    for dir in [
        home.join(".claude"),
        bin.clone(),
        elsewhere.clone(),
        root.join("reports/memory-health"),
    ] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(home.join(".claude/.credentials.json"), "{\"token\":\"x\"}").unwrap();
    let script = bin.join("claude");
    write_executable(
        &script,
        &format!(
            "#!/bin/sh\n[ \"$1\" = --version ] && {{ echo 2.0.0; exit 0; }}\nprintf report > '{root}/reports/memory-health/run.md'\nprintf out > '{elsewhere}/out.md'\nexit {exit}\n"
        ),
    );
    std::fs::create_dir_all(root.join("agents")).unwrap();
    std::fs::write(
        root.join("agents/nightly.md"),
        format!(
            "---\nschedule: \"@daily\"\nruntime: host\ntool: claude\nwrite:\n  - reports/memory-health\n  - {elsewhere}\n---\nGo.\n"
        ),
    )
    .unwrap();
    apply_switch(&root, switch);
    baseline(&root);
    AgentHall {
        _guard: guard,
        root,
        remote,
        home,
        bin,
    }
}

impl AgentHall {
    /// The run's receipt, or `None` when this kernel has no Landlock.
    #[expect(clippy::print_stderr, reason = "a Landlock-less kernel skips visibly")]
    fn run(&self) -> Option<std::process::Output> {
        let output = ivar()
            .current_dir(&self.root)
            .env("HOME", self.home.as_str())
            .env(
                "PATH",
                format!("{}:{}", self.bin, std::env::var("PATH").unwrap()),
            )
            .args(["--json", "agent", "run", "nightly", "--wait"])
            .output()
            .unwrap();
        if String::from_utf8_lossy(&output.stdout).contains("Landlock") {
            eprintln!("skipped: this kernel has no Landlock");
            return None;
        }
        Some(output)
    }
}

fn receipt(output: &std::process::Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn a_successful_run_commits_what_it_wrote_under_its_hall_roots_and_pushes() {
    let hall = agent_hall(0, Switch::AllOn);
    let Some(output) = hall.run() else { return };

    let receipt = receipt(&output);
    assert_eq!(receipt["outcome"], "succeeded", "{receipt}");
    let day = receipt["started_at"].as_str().unwrap()[..10].to_owned();
    let root = &hall.root;
    assert_eq!(
        subjects(root)[..2],
        [
            format!("docs(nightly): Record the {day} run"),
            "baseline".to_owned()
        ]
    );
    assert_eq!(touched(root, "HEAD"), ["reports/memory-health/run.md"]);
    assert_eq!(head(root), branch_tip(&hall.remote));
    assert_eq!(pending(root), "");
}

#[test]
fn a_failed_run_syncs_nothing() {
    let hall = agent_hall(1, Switch::AllOn);
    let before = head(&hall.root);
    let Some(output) = hall.run() else { return };

    assert_eq!(receipt(&output)["outcome"], "failed");
    assert_eq!(head(&hall.root), before);
    assert!(pending(&hall.root).contains("reports/memory-health/run.md"));
    assert_eq!(branch_tip(&hall.remote), before);
}

#[test]
fn a_run_with_auto_commit_off_commits_nothing() {
    let hall = agent_hall(0, Switch::NoCommit);
    let before = head(&hall.root);
    let Some(output) = hall.run() else { return };

    assert_eq!(receipt(&output)["outcome"], "succeeded");
    assert_eq!(head(&hall.root), before);
    assert!(pending(&hall.root).contains("reports/memory-health/run.md"));
}

#[test]
fn a_run_with_auto_push_off_commits_but_does_not_push() {
    let hall = agent_hall(0, Switch::NoPush);
    let before = head(&hall.root);
    let Some(output) = hall.run() else { return };

    assert_eq!(receipt(&output)["outcome"], "succeeded");
    assert_ne!(head(&hall.root), before);
    assert_eq!(branch_tip(&hall.remote), before);
}

#[test]
fn a_sync_warning_goes_to_the_receipt_and_not_to_the_outcome() {
    let hall = agent_hall(0, Switch::AllOn);
    git(&hall.root, &["branch", "--unset-upstream"]);
    let Some(output) = hall.run() else { return };

    let receipt = receipt(&output);
    assert_eq!(receipt["outcome"], "succeeded", "{receipt}");
    assert_eq!(output.status.code(), Some(0));
    assert!(
        receipt["sync_warnings"][0]
            .as_str()
            .unwrap()
            .starts_with("hall.push_skipped"),
        "{receipt}"
    );
}
