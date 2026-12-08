//! Tests for the human and JSON surfaces of `ivar repo pull`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;

/// The human surface renders a resolved repo distinctly, and the summary
/// counts it separately from refreshed.
#[test]
fn the_human_surface_renders_a_resolved_repo() {
    let outcome = PullOutcome {
        root: Utf8PathBuf::from("/hall"),
        repos: vec![
            RepoPull {
                repo: RepoName::new("api").unwrap(),
                status: PullStatus::Resolved,
                setup: None,
            },
            RepoPull {
                repo: RepoName::new("web").unwrap(),
                status: PullStatus::Refreshed,
                setup: None,
            },
        ],
    };

    let mut out = Vec::new();
    outcome.write_human(&mut out).unwrap();

    assert_eq!(
        String::from_utf8(out).unwrap(),
        "Pulled in /hall:\n\
             \x20 api  resolved — local commits were duplicates already upstream; reset to the remote tip\n\
             \x20 web  refreshed\n\
             refreshed: 1  resolved: 1  failed: 0  skipped: 0\n"
    );
}

/// The human surface renders a diagnosed skip with its commit lists under the
/// "skipped" line.
#[test]
fn the_human_surface_renders_a_diagnosed_skip() {
    use crate::git::CommitInfo;

    let outcome = PullOutcome {
        root: Utf8PathBuf::from("/hall"),
        repos: vec![RepoPull {
            repo: RepoName::new("api").unwrap(),
            status: PullStatus::Skipped {
                reason: "cannot fast-forward".to_owned(),
                divergence: Some(crate::git::Divergence {
                    local_only: vec![CommitInfo {
                        sha: "abcdef1234567890".to_owned(),
                        subject: "local commit".to_owned(),
                    }],
                    remote_only: vec![CommitInfo {
                        sha: "1234567890abcdef".to_owned(),
                        subject: "remote commit".to_owned(),
                    }],
                }),
            },
            setup: None,
        }],
    };

    let mut out = Vec::new();
    outcome.write_human(&mut out).unwrap();

    assert_eq!(
        String::from_utf8(out).unwrap(),
        "Pulled in /hall:\n  api  skipped — cannot fast-forward\n\
             \x20     api is 1 commit(s) ahead — only here:\n\
             \x20       abcdef12  local commit\n\
             \x20     api is 1 commit(s) behind — only upstream:\n\
             \x20       12345678  remote commit\n\
             refreshed: 0  resolved: 0  failed: 0  skipped: 1\n"
    );
}

#[test]
fn the_human_surface_reports_per_repo_status_and_the_counts() {
    let outcome = PullOutcome {
        root: Utf8PathBuf::from("/hall"),
        repos: vec![
            RepoPull {
                repo: RepoName::new("api").unwrap(),
                status: PullStatus::Refreshed,
                setup: None,
            },
            RepoPull {
                repo: RepoName::new("web").unwrap(),
                status: PullStatus::Failed {
                    reason: "no worktree".to_owned(),
                },
                setup: None,
            },
            RepoPull {
                repo: RepoName::new("app").unwrap(),
                status: PullStatus::Skipped {
                    reason: "diverged".to_owned(),
                    divergence: None,
                },
                setup: None,
            },
        ],
    };

    let mut out = Vec::new();
    outcome.write_human(&mut out).unwrap();

    assert_eq!(
        String::from_utf8(out).unwrap(),
        "Pulled in /hall:\n  api  refreshed\n  web  FAILED — no worktree\n  app  skipped — diverged\n\
             refreshed: 1  resolved: 0  failed: 1  skipped: 1\n"
    );
}

#[test]
fn the_json_surface_carries_the_status_per_repo() {
    let outcome = PullOutcome {
        root: Utf8PathBuf::from("/hall"),
        repos: vec![RepoPull {
            repo: RepoName::new("api").unwrap(),
            status: PullStatus::Refreshed,
            setup: None,
        }],
    };

    let json = serde_json::to_string(&Report::new(outcome)).unwrap();

    assert_eq!(
        json,
        r#"{"ok":true,"root":"/hall","repos":[{"repo":"api","status":"refreshed"}]}"#
    );
}
