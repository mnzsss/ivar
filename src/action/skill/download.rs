//! The repositories a command downloads, each one once.

use std::collections::BTreeMap;

use camino::Utf8Path;

use crate::action::Ctx;
use crate::error::Failure;
use crate::infra::fs;

/// Download `repo` at `git_ref` and extract it into a temporary directory.
pub(crate) fn fetch(ctx: &Ctx, repo: &str, git_ref: &str) -> Result<fs::TempDir, Failure> {
    let tarball_bytes = ctx.fetch_tarball(repo, git_ref)?;

    let temp_dir = fs::TempDir::new().map_err(|e| {
        Failure::failed(
            "skill.add.temp_dir",
            format!("could not create temporary directory: {e}"),
        )
    })?;

    super::extract_tarball_into(&tarball_bytes, temp_dir.path()).map_err(|e| {
        Failure::failed(
            "skill.add.extract_failed",
            format!("could not extract tarball: {e}"),
        )
    })?;

    Ok(temp_dir)
}

/// What one command has downloaded so far, by repository and ref.
#[derive(Debug, Default)]
pub(crate) struct Downloads(BTreeMap<(String, String), Result<fs::TempDir, Failure>>);

impl Downloads {
    /// The directory `repo` at `git_ref` is extracted in.
    ///
    /// A download that failed is not tried again: thirty skills of a
    /// repository nobody can reach wait for one timeout, not thirty.
    pub(crate) fn get(
        &mut self,
        ctx: &Ctx,
        repo: &str,
        git_ref: &str,
    ) -> Result<&Utf8Path, Failure> {
        self.0
            .entry((repo.to_owned(), git_ref.to_owned()))
            .or_insert_with(|| fetch(ctx, repo, git_ref))
            .as_ref()
            .map(fs::TempDir::path)
            .map_err(Clone::clone)
    }
}
