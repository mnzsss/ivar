//! Public, synthetic hall in the state of a fresh checkout. No harness or MCP
//! process is launched, and no provider credentials are needed.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::Value;

use crate::common::{hall_root, ivar};

const MANIFEST: &str = include_str!("../golden/context_m1/ivar.json");
const HALL: &str = "# Fixture hall\n\nKeep records in plain text.\n";
const SKILL: &str = "---\nname: personal\ndescription: Personal notes\n---\nUse short notes.\n";

struct Hall {
    _temp: tempfile::TempDir,
    root: Utf8PathBuf,
    home: Utf8PathBuf,
}

impl Hall {
    fn new() -> Self {
        let (_temp, root) = hall_root();
        let home = root.parent().unwrap().join("home");
        let hall = Self { _temp, root, home };
        write(&hall.root.join("ivar.json"), MANIFEST);
        write(&hall.root.join("HALL.md"), HALL);
        write(&hall.home.join(".codex/config.toml"), "");
        hall
    }

    fn command(&self, args: &[&str]) -> assert_cmd::Command {
        let mut command = ivar();
        command
            .current_dir(&self.root)
            .env_remove("IVAR_SESSION_ID")
            .env_remove("IVAR_HALL_ROOT")
            .env("HOME", &self.home)
            .env("CODEX_HOME", self.home.join(".codex"))
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("XDG_CACHE_HOME", self.home.join(".cache"))
            .env("XDG_DATA_HOME", self.home.join(".local/share"))
            .env("XDG_STATE_HOME", self.home.join(".local/state"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("NO_COLOR", "1")
            .args(args);
        command
    }

    fn run(&self, args: &[&str], code: i32) -> String {
        let mut command = self.command(args);
        let result = command.assert().code(code);
        String::from_utf8(result.get_output().stdout.clone()).unwrap()
    }

    fn inspect(&self) -> Value {
        serde_json::from_str(&self.run(&["--json", "context", "inspect"], 0)).unwrap()
    }
}

fn write(path: &Utf8Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn snapshot(name: &str, actual: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/context_m1")
        .join(name);
    if std::env::var_os("IVAR_UPDATE_CONTEXT_FIXTURE").is_some() {
        std::fs::write(&path, actual).unwrap();
    }
    assert_eq!(actual, std::fs::read_to_string(&path).unwrap(), "{name}");
}

fn assert_policy(inventory: &Value) {
    assert!(inventory["sources"].as_array().unwrap().iter().any(|row| {
        row["class"] == "policy" && row["origin"] == "HALL.md" && row["counted"] == true
    }));
}

fn seed_defects(hall: &Hall) {
    hall.run(&["sync"], 0);
    // Leave the tracked hall skill in place with its generated target absent,
    // as in a checkout before the first sync.
    write(
        &hall.root.join(".ivar/skills/ledger/SKILL.md"),
        "---\nname: ledger\ndescription: Keep a ledger\n---\nRecord each transfer.\n",
    );
    write(
        &hall.root.parent().unwrap().join("AGENTS.md"),
        "Legacy parent rules.\n",
    );
    for dir in [".codex/skills", ".agents/skills"] {
        write(&hall.home.join(dir).join("personal/SKILL.md"), SKILL);
    }
    write(
        &hall.root.join("docs/memory/preference/format.md"),
        "---\ntitle: Format\nkind: preference\n---\nUse plain text.\n",
    );
}

#[test]
fn public_context_fixture() {
    let hall = Hall::new();
    seed_defects(&hall);

    let inventory = hall.inspect();
    assert_policy(&inventory);
    let same_inputs = Hall::new();
    seed_defects(&same_inputs);
    assert_eq!(inventory, same_inputs.inspect());
    for class in [
        "policy",
        "instruction",
        "skill",
        "tool_schema",
        "memory",
        "injected",
        "external",
    ] {
        assert!(
            inventory["sources"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["class"] == class),
            "{class}"
        );
    }
    snapshot(
        "inspect.txt",
        &hall
            .run(&["context", "inspect"], 0)
            .replace(hall.root.as_str(), "<fixture>/hall"),
    );
    snapshot(
        "inspect.json",
        &format!("{}\n", serde_json::to_string_pretty(&inventory).unwrap()),
    );

    hall.run(&["context", "inspect", "--save", "before"], 0);
    let hall_file = hall.root.join("HALL.md");
    let legacy = std::fs::read_to_string(&hall_file).unwrap();
    let explicit = legacy.replace(
        "Keep records in plain text.",
        "<!-- ivar:policy:start -->\nKeep records in plain text.\n<!-- ivar:policy:end -->\n\nReview the ledger.",
    );
    assert_ne!(legacy, explicit);
    write(&hall_file, &explicit);
    assert_policy(&hall.inspect());
    hall.run(&["context", "inspect", "--save", "after"], 0);
    let diff_args = ["context", "diff", "before", "after"];
    let diff_json: Value =
        serde_json::from_str(&hall.run(&["--json", "context", "diff", "before", "after"], 0))
            .unwrap();
    let mut diff = hall.run(&diff_args, 0);
    for side in ["before", "after"] {
        diff = diff.replace(diff_json[side]["created_at"].as_str().unwrap(), "<time>");
    }
    snapshot("diff.txt", &diff);

    // Snapshot the defect state, before the policy edit. Exclude the
    // age-dependent pricing advisory and its continuation line.
    write(&hall_file, &legacy);
    let doctor = hall.run(&["doctor"], 1);
    let doctor = doctor
        .replace(hall.root.parent().unwrap().as_str(), "<fixture>")
        .lines()
        .filter(|line| {
            !line.contains("context.pricing_stale")
                && !line.contains("treat estimated costs as old prices")
        })
        .collect::<Vec<_>>()
        .join("\n");
    for code in [
        "codex.hall_untrusted",
        "context.duplicate",
        "context.measurement_gap",
    ] {
        assert!(doctor.contains(code), "{code}\n{doctor}");
    }
    snapshot("doctor.txt", &format!("{doctor}\n"));
}

#[test]
fn existing_hall_works_without_context_settings() {
    let hall = Hall::new();
    // Seed the normal provider files, then put the hall's older manifest in
    // place. Version 4 predates derived skill targets and has no context settings.
    let manifest = MANIFEST.replace("\"codex\"", "\"claude-code\"");
    let manifest_path = hall.root.join("ivar.json");
    write(&manifest_path, &manifest);
    hall.run(&["sync"], 0);
    let hall_path = hall.root.join("HALL.md");
    let instructions = std::fs::read_to_string(&hall_path).unwrap();
    let manifest = manifest.replace("\"version\": 5", "\"version\": 4");
    write(&manifest_path, &manifest);

    hall.run(&["status"], 0);
    assert_policy(&hall.inspect());
    let session: Value =
        serde_json::from_str(&hall.run(&["--json", "session", "start", "--detached"], 0)).unwrap();
    let id = session["session_id"].as_str().unwrap();
    let diff = hall.run(&["context", "diff", id, id], 0);
    assert!(diff.contains("No differences."), "{diff}");
    assert_eq!(std::fs::read_to_string(manifest_path).unwrap(), manifest);
    assert_eq!(std::fs::read_to_string(hall_path).unwrap(), instructions);
}

#[test]
fn context_forget_counts_captures_and_combines_flags() {
    let hall = Hall::new();
    let captures = hall.root.join(".ivar/context/captures");
    let forget = |flags: &[&str], code| {
        let mut args = vec!["--json", "context", "forget"];
        args.extend_from_slice(flags);
        serde_json::from_str::<Value>(&hall.run(&args, code)).unwrap()
    };
    assert_eq!(forget(&["--captures"], 0)["captures"], 0);
    std::fs::create_dir_all(&captures).unwrap();
    hall.run(&["context", "inspect", "--save", "kept"], 0);
    write(&captures.join("first/x.md"), "one");
    write(&captures.join("second/x.md"), "two");
    let only = forget(&["--captures"], 0);
    assert_eq!(only["captures"], 2);
    assert_eq!(only["snapshots"], 0);

    write(&captures.join("third/x.md"), "three");
    let combined = forget(&["--snapshot", "kept", "--captures"], 0);
    assert_eq!(combined["snapshots"], 1);
    assert_eq!(combined["captures"], 1);

    hall.run(&["context", "inspect", "--save", "also-deleted"], 0);
    let file = captures.join("fourth/x.md");
    write(&file, "four");
    let all = forget(&[], 0);
    assert_eq!(all["captures"], 1);
    assert_eq!(all["snapshots"], 1);
    assert!(!file.exists());
}

#[test]
fn context_forget_reports_partial_deletion() {
    let hall = Hall::new();
    let captures = hall.root.join(".ivar/context/captures");
    std::fs::create_dir_all(captures.parent().unwrap()).unwrap();
    hall.run(&["context", "inspect", "--save", "snapshot"], 0);
    let outside = hall.root.join("outside");
    write(&outside.join("session/x.md"), "keep");
    std::os::unix::fs::symlink(&outside, &captures).unwrap();
    let report: Value =
        serde_json::from_str(&hall.run(&["--json", "context", "forget"], 1)).unwrap();
    assert_eq!(report["snapshots"], 1);
    assert_eq!(report["captures"], 0);
    assert_eq!(
        report["warnings"][0]["code"],
        "context.capture_delete_failed"
    );
    assert!(outside.join("session/x.md").is_file());
}

#[test]
fn session_start_purges_expired_captures_and_warns_on_purge_errors() {
    use std::fs::{self, FileTimes};
    use std::time::SystemTime;

    let hall = Hall::new();
    write(
        &hall.root.join("ivar.json"),
        &MANIFEST.replace("codex", "claude-code"),
    );
    hall.run(&["sync"], 0);
    let captures = hall.root.join(".ivar/context/captures");
    let expired = captures.join("expired/x.md");
    write(&expired, "old capture");
    fs::File::open(&expired)
        .unwrap()
        .set_times(FileTimes::new().set_modified(SystemTime::UNIX_EPOCH))
        .unwrap();
    hall.run(&["session", "start", "--detached"], 0);
    assert!(!expired.parent().unwrap().exists());

    fs::remove_dir(&captures).unwrap();
    fs::write(&captures, "obstructed").unwrap();
    let result: Value =
        serde_json::from_str(&hall.run(&["--json", "session", "start", "--detached"], 0)).unwrap();
    assert!(
        result["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| { warning["code"] == "session.capture_purge_failed" })
    );
}
