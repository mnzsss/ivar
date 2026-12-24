//! The git half of `ivar init`: make the hall root a repository and give it an
//! `origin`. What it shows of an address never includes a credential.

use camino::Utf8Path;

use crate::error::{Failure, FixAction, Report, Warning};
use crate::git::inside_work_tree;
use crate::infra::git_url::hide_credentials;
use crate::infra::proc;

use super::init::InitOutcome;

/// The `--origin` value, validated: non-empty, and not shaped like a git
/// option (`git remote add origin -x` would parse it as a flag).
pub(super) fn validate_origin(raw: Option<&str>) -> Result<Option<String>, Failure> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let url = raw.trim();
    if url.is_empty() || url.starts_with('-') {
        let shown = hide_credentials(raw);
        return Err(Failure::blocked(
            "hall.origin_invalid",
            format!("`{shown}` is not a usable origin URL"),
        )
        .expected("a git remote URL or path, not empty and not starting with `-`")
        .actual(format!("`{shown}`"))
        .fix(FixAction::safe(
            "hall.pass_origin",
            "Pass the repository's URL, e.g. `--origin git@github.com:acme/hall.git`.",
        )));
    }
    Ok(Some(url.to_owned()))
}

/// Run `git` in `root`, returning its output, or the failure text.
fn run_git(root: &Utf8Path, args: &[&str]) -> Result<proc::Output, String> {
    proc::capture(
        &proc::Command::new("git")
            .args(args.iter().copied())
            .cwd(root),
    )
    .map_err(|error| error.to_string())
}

/// The `origin` URL of the repository `root` is in, if it has one.
fn current_origin(root: &Utf8Path) -> Option<String> {
    run_git(root, &["remote", "get-url", "origin"])
        .ok()
        .filter(proc::Output::success)
        .map(|out| out.stdout.trim().to_owned())
        .filter(|url| !url.is_empty())
}

/// Blocked when `root` is already in a repository whose `origin` is a
/// different URL than `wanted`. Never overwrites; shows both URLs, without the
/// credential either may carry.
pub(super) fn check_origin_conflict(root: &Utf8Path, wanted: &str) -> Result<(), Failure> {
    if !inside_work_tree(root) {
        return Ok(());
    }
    match current_origin(root) {
        Some(existing) if existing != wanted => {
            let (existing, wanted) = (hide_credentials(&existing), hide_credentials(wanted));
            let note = if existing == wanted {
                ", with another credential"
            } else {
                ""
            };
            Err(Failure::blocked(
                "hall.origin_conflict",
                format!("the hall's repository already has an `origin` ({existing}{note})"),
            )
            .expected(format!("`origin` to be `{wanted}`, or absent"))
            .actual(format!("`origin` is `{existing}`{note}"))
            .fix(FixAction::safe(
                "hall.keep_origin",
                "Run `ivar init` without `--origin`, or pass the URL `origin` already has.",
            ))
            .fix(FixAction::unsafe_(
                "hall.replace_origin",
                format!(
                    "Run `git remote set-url origin <url>` in `{root}` if you mean to change it."
                ),
            )))
        }
        _ => Ok(()),
    }
}

/// Make the hall root a git repository with the requested `origin`, then
/// record what is true in the outcome. Failures are warnings: the manifest is
/// already durable, and repeating `ivar init --git/--origin` finishes the job.
pub(super) fn apply_git(report: &mut Report<InitOutcome>, root: &Utf8Path, origin: Option<&str>) {
    let warn = |report: &mut Report<InitOutcome>, what: String| {
        report.warn(Warning::new("hall.git_failed", root.as_str(), what));
    };

    if !inside_work_tree(root) {
        match run_git(root, &["init", "-q", "-b", "main"]) {
            Ok(out) if out.success() => {}
            Ok(out) => warn(report, format!("`git init` failed: {}", out.diagnostic())),
            Err(error) => warn(report, format!("could not run `git init`: {error}")),
        }
    }

    report.value.git = inside_work_tree(root);
    if !report.value.git {
        return;
    }

    if let Some(url) = origin
        && current_origin(root).is_none()
    {
        match run_git(root, &["remote", "add", "origin", url]) {
            Ok(out) if out.success() => {}
            Ok(out) => warn(
                report,
                format!("`git remote add origin` failed: {}", out.diagnostic()),
            ),
            Err(error) => warn(
                report,
                format!("could not run `git remote add origin`: {error}"),
            ),
        }
    }
    report.value.origin = current_origin(root).map(|url| hide_credentials(&url));
}
