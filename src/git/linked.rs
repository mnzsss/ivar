//! Link only this directory to a remote; naming its git dir prevents a parent
//! repository from being mistaken for the global skills repository.

use camino::Utf8Path;

use crate::infra::{fs, github, hash, proc};

use super::{Error, exec};

const FIRST_BRANCH: &str = "main";

fn git_in(dir: &Utf8Path) -> proc::Command {
    exec::git()
        .arg("--git-dir")
        .arg(dir.join(".git").to_string())
        .cwd(dir)
}

/// Whether this exact folder has a `.git` entry, without asking a parent git.
///
/// # Errors
///
/// Returns [`Error`] if the filesystem cannot check the entry.
pub fn is_repository(dir: &Utf8Path) -> Result<bool, Error> {
    Ok(fs::exists(&dir.join(".git"))?)
}

/// The origin of this folder's repository, if it has one.
///
/// # Errors
///
/// Returns [`Error`] if git cannot read this repository's config.
pub fn origin(dir: &Utf8Path) -> Result<Option<String>, Error> {
    if !is_repository(dir)? {
        return Ok(None);
    }
    let command = git_in(dir).args(["config", "--get", "remote.origin.url"]);
    let output = proc::capture(&command)?;
    match output.code {
        Some(0) => Ok(Some(output.stdout.trim().to_owned())),
        Some(1) => Ok(None),
        _ => Err(Error::Refused {
            command: command.display(),
            detail: output.diagnostic(),
        }),
    }
}

/// Make this exact folder a repository and set up its local exclusions/helper.
///
/// # Errors
///
/// Returns [`Error`] if git or the filesystem cannot complete a step.
pub fn link(dir: &Utf8Path, url: &str) -> Result<(), Error> {
    let command = git_in(dir).args(["init", "--quiet", "--initial-branch", FIRST_BRANCH]);
    exec::run(&command)?;
    let info = dir.join(".git/info");
    fs::ensure_dir(&info)?;
    let exclude = info.join("exclude");
    let old = if fs::exists(&exclude)? {
        fs::read_text(&exclude)?.unwrap_or_default()
    } else {
        String::new()
    };
    let mut lines = old.lines().map(str::to_owned).collect::<Vec<_>>();
    for entry in hash::LEFT_BY_PROGRAMS {
        if !lines.iter().any(|line| line == entry) {
            lines.push(entry.to_owned());
        }
    }
    fs::write_text(&exclude, &format!("{}\n", lines.join("\n")))?;
    if github::is_github_https(url) {
        let check = git_in(dir).args(["config", "--local", "--get", "credential.helper"]);
        let output = proc::capture(&check)?;
        if output.code == Some(1) {
            exec::run(&git_in(dir).args([
                "config",
                "--local",
                "credential.helper",
                "!ivar git-credential",
            ]))?;
        } else if !output.success() {
            return Err(Error::Refused {
                command: check.display(),
                detail: output.diagnostic(),
            });
        }
    }
    if origin(dir)?.is_none() {
        exec::run(&git_in(dir).args(["remote", "add", "origin", url]))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/unit/git/linked.rs"]
mod tests;
