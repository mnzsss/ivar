//! Keep the immutable content named by a global skill pointer.

use camino::Utf8Path;

use crate::action::skill::download::Downloads;
use crate::domain::skill::ExternalRef;
use crate::error::Failure;
use crate::infra::{fs, hash};

use super::Global;

impl Global {
    pub(super) fn download(
        &self,
        ctx: &super::Ctx,
        downloads: &mut Downloads,
        id: &str,
        source: &ExternalRef,
        commit: &str,
    ) -> Result<(), Failure> {
        let target = self.layout.download(id, commit);
        let hash_file = self.layout.download_hash(id, commit);
        let existing = fs::read_symlink(&target)?;
        if matches!(existing, fs::SymlinkTarget::Target(_)) {
            return Err(unsafe_download(id, &target, "is a symbolic link"));
        }
        if existing == fs::SymlinkTarget::NotASymlink && !fs::is_real_dir(&target)? {
            return Err(unsafe_download(id, &target, "is not a folder"));
        }
        let hash_link = fs::read_symlink(&hash_file)?;
        if matches!(hash_link, fs::SymlinkTarget::Target(_)) {
            if existing == fs::SymlinkTarget::Absent {
                return Err(unsafe_download(id, &hash_file, "is a symbolic link"));
            }
            return Ok(());
        }
        let mut replace = false;
        if existing != fs::SymlinkTarget::Absent {
            let recorded = match fs::read_text(&hash_file) {
                Ok(Some(text)) => text,
                _ => return Ok(()),
            };
            let mut lines = recorded.split_terminator('\n');
            let expected_hash = lines.next();
            let expected_path = lines.next();
            let well_formed =
                expected_hash.is_some() && expected_path.is_some() && lines.next().is_none();
            if !well_formed {
                return Ok(());
            }
            let Ok(current_hash) = hash::contents(&target) else {
                return Ok(());
            };
            if expected_hash != Some(current_hash.as_str()) {
                return Ok(());
            }
            if expected_path == Some(source.path.as_str()) {
                return Ok(());
            }
            replace = true;
        }
        let extracted = downloads.get(ctx, &source.repo, commit)?;
        let repo_root = crate::action::skill::find_repo_root(extracted);
        let skill_dir = if source.path.is_empty() || source.path == "." {
            repo_root.clone()
        } else {
            repo_root.join(&source.path)
        };
        if !fs::is_file(&skill_dir.join("SKILL.md"))? {
            return Err(Failure::blocked(
                "skill.global.path_not_found",
                format!(
                    "`{}` has no skill at `{}` in commit {commit}",
                    source.repo, source.path
                ),
            )
            .expected("the folder the skill was added from")
            .actual("it was moved or deleted in the repository"));
        }
        let stage = fs::TempDir::new_in(&self.layout.staging())?;
        let staged = stage.path().join("content");
        fs::copy_dir_within(&skill_dir, &staged, &repo_root)
            .map_err(|error| copy_failure(id, error))?;
        let digest = hash::contents(&staged).map_err(|error| {
            let cause = match Failure::from(error) {
                failure if failure.code == "hash.walk_failed" => {
                    format!("{}: {}", failure.what, failure.actual.unwrap_or_default())
                }
                failure => failure.what,
            };
            Failure::failed(
                "skill.add.copy_failed",
                format!("could not copy skill `{id}`: {cause}"),
            )
        })?;
        fs::ensure_dir(&self.layout.downloads(id))?;
        if replace {
            fs::rename(&target, &stage.path().join("old-content"))?;
        }
        fs::write_text(&hash_file, &format!("{digest}\n{}\n", source.path))?;
        fs::swap_into_place(&staged, &target)?;
        Ok(())
    }

    pub(super) fn write_pointer(&self, id: &str, source: &ExternalRef) -> Result<(), Failure> {
        let stage = fs::TempDir::new_in(&self.layout.staging())?;
        let skill = stage.path().join(id);
        fs::ensure_dir(&skill)?;
        let text = crate::store::global::pointer(id, source).map_err(Failure::from)?;
        fs::write_text(&skill.join("SKILL.md"), &text)?;
        fs::rename(&skill, &self.layout.skill(id))?;
        Ok(())
    }
}

fn copy_failure(id: &str, error: fs::Error) -> Failure {
    Failure::failed(
        "skill.add.copy_failed",
        format!("could not copy skill `{id}`: {}", Failure::from(error).what),
    )
}

fn unsafe_download(id: &str, path: &Utf8Path, reason: &str) -> Failure {
    Failure::failed(
        "skill.add.copy_failed",
        format!("could not copy skill `{id}`: downloaded path `{path}` {reason}"),
    )
}
