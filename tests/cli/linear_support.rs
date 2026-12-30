//! A hall whose Linear server is a fake one on the loopback.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use camino::Utf8PathBuf;
use serde_json::{Value, json};

use crate::common::fake_linear::{FakeLinear, issue, task};
use crate::common::{hall_root, ivar};

/// What a packet needs around its contract to pass the packet lint.
const PACKET: &str = "### Task 1: Write the CSV\n\n<!-- linear:ABC-2 -->\n<!-- /linear -->\n\n**Readers:**\n\n```text\nno readers outside the declared files\n```\n\n- [ ] Write it\n";
const PLAN: &str = "# Export\n\n### Wave 1 — Export\n";

pub(super) struct Hall {
    _guard: tempfile::TempDir,
    pub(super) root: Utf8PathBuf,
    pub(super) linear: FakeLinear,
}

/// ABC-1 with one sub-issue, ABC-2.
pub(super) fn abc(description: &str, contract: &str) -> Value {
    let mut raw = issue("ABC-1", "Export orders", description);
    raw["subIssues"]["items"] = json!([task("ABC-2", "Write the CSV", contract)]);
    raw
}

impl Hall {
    /// A hall that declares the fake server, which has [`abc`].
    pub(super) fn new() -> Self {
        let (guard, root) = hall_root();
        let hall = Self {
            _guard: guard,
            root,
            linear: FakeLinear::start(&abc("Write a CSV.", "One line per order.")),
        };
        hall.run(&["init"], 0);
        hall.linear.declare(&hall.root);
        hall.run(&["sync"], 0);
        hall
    }

    /// The feature `export`, created from ABC-1.
    pub(super) fn linked() -> Self {
        let hall = Self::new();
        hall.run(&["feature", "create", "export", "--issue", "ABC-1"], 0);
        hall
    }

    /// `linked`, with a session, and every gate approved.
    pub(super) fn approved() -> Self {
        let hall = Self::linked();
        hall.run(&["session", "start", "export", "--detached"], 0);
        hall.write("plan.md", PLAN);
        hall.write("tasks/01-csv.md", PACKET);
        hall.run(&["plan", "refresh", "export"], 0);
        hall.run(&["plan", "approve", "export", "requirements"], 0);
        hall.run(&["plan", "approve", "export", "plan"], 0);
        hall
    }

    /// Run `ivar --json`, expect `code` and return what it printed.
    pub(super) fn run(&self, args: &[&str], code: i32) -> Value {
        let assert = ivar()
            .current_dir(&self.root)
            .env_remove("IVAR_SESSION_ID")
            .arg("--json")
            .args(args)
            .assert()
            .code(code);
        serde_json::from_slice(&assert.get_output().stdout).expect("the command emits JSON")
    }

    /// Run `ivar`, expect `code` and return the text a person reads.
    pub(super) fn text(&self, args: &[&str], code: i32) -> String {
        let assert = ivar()
            .current_dir(&self.root)
            .env_remove("IVAR_SESSION_ID")
            .args(args)
            .assert()
            .code(code);
        String::from_utf8(assert.get_output().stdout.clone()).unwrap()
    }

    /// How many comparisons the feature says were skipped.
    pub(super) fn skipped(&self) -> u64 {
        let status = self.run(&["plan", "status", "export"], 0);
        status["linear"]["skipped_checks"].as_u64().unwrap_or(0)
    }

    fn path(&self, file: &str) -> Utf8PathBuf {
        self.root.join(".ivar/features/export").join(file)
    }

    pub(super) fn write(&self, file: &str, text: &str) {
        let path = self.path(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    pub(super) fn exists(&self, file: &str) -> bool {
        self.path(file).exists()
    }

    pub(super) fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.path(file)).unwrap()
    }

    /// How many times ivar asked Linear for the issue.
    pub(super) fn calls(&self) -> usize {
        let requests = self.linear.requests();
        requests
            .iter()
            .filter(|request| request["method"] == "tools/call")
            .count()
    }
}
