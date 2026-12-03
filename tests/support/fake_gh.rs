//! A fake `gh` on `PATH` implementing the exact contract ivar's PR operations
//! rely on, for integration tests that must never reach the network.
//!
//! The fake answers the same commands and exit codes the real GitHub CLI does:
//!
//! ```text
//! gh pr list --head <branch> --state <open|all> --json url,number,state,mergeCommit,headRefOid
//! gh pr create --base <parent> --head <child> --title <title> --body <body>
//! gh pr checks <url> --required --json name,bucket,state,link
//! gh pr merge <url> --merge|--squash|--rebase --match-head-commit <sha> [--subject <text>]
//! gh pr view <url> --json url,number,state,mergeCommit,headRefOid
//! gh pr comment <url> --body <body>
//! ```
//!
//! State is modelled, not mocked away: pass/fail/pending checks, a merge
//! queue (a merge lands `QUEUED` and the next `pr view` observes `MERGED`),
//! head movement (the head OID is resolved live from git, so a pushed commit
//! shows up), merge failure (a `--match-head-commit` mismatch refuses), and a
//! merged result SHA (the fake performs a real merge in the origin the
//! insteadOf rewrite points at, so the result commit genuinely exists in the
//! parent's history).
//!
//! Linked from `tests/support/integration.rs`, which reexports it as
//! `common::FakeGh`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    dead_code
)]

use camino::Utf8PathBuf;

/// A fake `gh` installed into a bin dir, with its state and log files.
pub(crate) struct FakeGh {
    /// The bin dir holding the `gh` script; prepend to `PATH`.
    pub(crate) dir: Utf8PathBuf,
    /// PR state: `cwd|head|url|base|state|queue|created_oid|title|body|is_draft|pinned_head` lines.
    pub(crate) state: Utf8PathBuf,
    /// Check state: `url|name|bucket|state|link` lines.
    pub(crate) checks: Utf8PathBuf,
    /// Every invocation, one per line.
    pub(crate) log: Utf8PathBuf,
}

/// The fake `gh` script, `fake_gh.sh`. State files are named by
/// `GH_FAKE_STATE`, `GH_FAKE_CHECKS`, and `GH_FAKE_LOG`; each invocation
/// appends its argv to the log. It runs on every `gh` call a test makes, so it
/// keeps to shell builtins wherever a fork is not needed.
const FAKE_GH: &str = include_str!("fake_gh.sh");

impl FakeGh {
    /// Install the fake `gh` into a bin dir next to `root`, with empty state
    /// and log files.
    pub(crate) fn install(root: &camino::Utf8Path) -> Self {
        let dir = root.parent().unwrap().join("fake-bin");
        std::fs::create_dir_all(&dir).unwrap();
        let gh = dir.join("gh");
        std::fs::write(&gh, FAKE_GH).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let state = dir.join("prs");
        let checks = dir.join("checks");
        let log = dir.join("log");
        std::fs::write(&state, "").unwrap();
        std::fs::write(&checks, "").unwrap();
        std::fs::write(&log, "").unwrap();
        Self {
            dir,
            state,
            checks,
            log,
        }
    }

    /// Every `gh` invocation, one per line.
    pub(crate) fn log(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap()
    }

    /// Replace the body of the first comment on `pr_url`.
    pub(crate) fn set_comment(&self, pr_url: &str, body: &str) {
        let path = self.comments();
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let mut replaced = false;
        let lines: Vec<String> = text
            .lines()
            .map(
                |line| match line.split('|').collect::<Vec<_>>().as_slice() {
                    [url, id, _, rest @ ..] if !replaced && *url == pr_url => {
                        replaced = true;
                        let mut fields = vec![*url, *id];
                        let escaped = comment_json(body);
                        fields.push(&escaped);
                        fields.extend(rest);
                        fields.join("|")
                    }
                    _ => line.to_owned(),
                },
            )
            .collect();
        assert!(replaced, "no comment on {pr_url} to replace in {text}");
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    }

    /// Append a comment on `pr_url` written by `author`.
    pub(crate) fn add_comment(&self, pr_url: &str, author: &str, body: &str) {
        use std::io::Write as _;
        let seq_path = format!("{}.comment_seq", self.state);
        let seq = std::fs::read_to_string(&seq_path)
            .ok()
            .and_then(|text| text.trim().parse::<u64>().ok())
            .unwrap_or(0)
            + 1;
        std::fs::write(&seq_path, format!("{seq}\n")).unwrap();
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.comments())
            .unwrap();
        writeln!(file, "{pr_url}|IC_{seq}|{}|{author}", comment_json(body)).unwrap();
    }

    /// Make `gh pr view --json <json_fields>` fail from now on.
    pub(crate) fn fail_pr_view(&self, json_fields: &str) {
        std::fs::write(format!("{}.fail_view.{json_fields}", self.state), "").unwrap();
    }

    /// Make `gh pr view --json <json_fields>` print invalid JSON from now on.
    pub(crate) fn malform_pr_view(&self, json_fields: &str) {
        std::fs::write(format!("{}.malformed_view.{json_fields}", self.state), "").unwrap();
    }

    /// Make `gh pr list` fail from now on.
    pub(crate) fn fail_pr_list(&self) {
        std::fs::write(format!("{}.fail_list", self.state), "").unwrap();
    }

    /// Make `gh api user` fail from now on.
    pub(crate) fn fail_api_user(&self) {
        std::fs::write(format!("{}.fail_api_user", self.state), "").unwrap();
    }

    /// Make `gh api graphql` fail from now on.
    pub(crate) fn fail_graphql(&self) {
        std::fs::write(format!("{}.fail_graphql", self.state), "").unwrap();
    }

    fn comments(&self) -> String {
        format!("{}.comments", self.state)
    }

    /// Declare a required check on `url`: `(name, bucket, state, link)`.
    /// Replaces any previous declaration for the same url.
    pub(crate) fn set_check(&self, url: &str, name: &str, bucket: &str, state: &str) {
        let text = std::fs::read_to_string(&self.checks).unwrap_or_default();
        let filtered = text
            .lines()
            .filter(|line| !line.starts_with(&format!("{url}|")))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(
            &self.checks,
            format!(
                "{filtered}\n{url}|{name}|{bucket}|{state}|https://github.com/acme/checks/{name}"
            ),
        )
        .unwrap();
    }

    /// Seed a pre-existing PR in `state` (`OPEN`, `MERGED`, `CLOSED`), so
    /// `pr list` run from `cwd` returns it for `branch`.
    pub(crate) fn set_existing_pr(
        &self,
        cwd: &camino::Utf8Path,
        branch: &str,
        url: &str,
        base: &str,
        state: &str,
    ) {
        let mut content = std::fs::read_to_string(&self.state).unwrap_or_default();
        if !content.is_empty() && !content.ends_with('\n') {
            content.push('\n');
        }
        use std::fmt::Write as _;
        let _ = writeln!(content, "{cwd}|{branch}|{url}|{base}|{state}|||||");
        std::fs::write(&self.state, content).unwrap();
    }

    /// Pin the head commit `gh` reports for the PR at `url` to `oid`, instead
    /// of the live tip of its branch — a PR whose branch has moved on since.
    pub(crate) fn set_pr_head(&self, url: &str, oid: &str) {
        let state = std::fs::read_to_string(&self.state).unwrap_or_default();
        let updated: String = state
            .lines()
            .map(|line| {
                let mut fields: Vec<&str> = line.split('|').collect();
                if fields.get(2) == Some(&url) {
                    while fields.len() < 11 {
                        fields.push("");
                    }
                    fields[10] = oid;
                }
                format!("{}\n", fields.join("|"))
            })
            .collect();
        std::fs::write(&self.state, updated).unwrap();
    }

    /// Seed a pre-existing draft PR in the fake state, so `pr list` returns
    /// it as an open draft for `branch`. This bypasses `pr create` — it is
    /// for tests that need a PR to already exist before delivery runs.
    pub(crate) fn set_existing_draft_pr(
        &self,
        cwd: &camino::Utf8Path,
        branch: &str,
        url: &str,
        base: &str,
    ) {
        let state = std::fs::read_to_string(&self.state).unwrap_or_default();
        let line = format!("{cwd}|{branch}|{url}|{base}|OPEN||||||1\n");
        let mut content = state;
        if !content.is_empty() && !content.ends_with('\n') {
            content.push('\n');
        }
        content.push_str(&line);
        std::fs::write(&self.state, content).unwrap();
    }

    /// Set the forge state (`OPEN`, `MERGED`, `CLOSED`) of an existing PR.
    pub(crate) fn set_pr_state(&self, url: &str, pr_state: &str) {
        let state = std::fs::read_to_string(&self.state).unwrap_or_default();
        let updated: String = state
            .lines()
            .map(|line| {
                let mut fields: Vec<&str> = line.split('|').collect();
                if fields.get(2) == Some(&url) && fields.len() > 4 {
                    fields[4] = pr_state;
                }
                format!("{}\n", fields.join("|"))
            })
            .collect();
        std::fs::write(&self.state, updated).unwrap();
    }

    /// Set the draft state (field 8) of an existing PR in the fake state.
    /// `is_draft` = `true` sets the field to `1`; `false` clears it.
    pub(crate) fn set_pr_draft_state(&self, url: &str, is_draft: bool) {
        let state = std::fs::read_to_string(&self.state).unwrap_or_default();
        let new_state: String = state
            .lines()
            .map(|line| {
                if line.contains(&format!("|{url}|")) {
                    // Rebuild the line: set field 10 (is_draft).
                    let fields: Vec<&str> = line.split('|').collect();
                    if fields.len() >= 7 {
                        let draft_val = if is_draft { "1" } else { "" };
                        // Ensure at least 10 fields for the draft field.
                        let mut f: Vec<&str> = fields.clone();
                        while f.len() < 10 {
                            f.push("");
                        }
                        f[9] = draft_val;

                        f.join("|")
                    } else {
                        line.to_owned()
                    }
                } else {
                    line.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut final_state = new_state;
        if !final_state.is_empty() && !final_state.ends_with('\n') {
            final_state.push('\n');
        }
        std::fs::write(&self.state, final_state).unwrap();
    }
}

fn comment_json(body: &str) -> String {
    assert!(
        !body.contains('|'),
        "fake gh cannot store a value containing |"
    );
    body.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\t', "\\t")
        .replace('\r', "\\r")
        .replace('\n', "\\n")
}
