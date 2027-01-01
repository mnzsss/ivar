//! What a sync would send, told without reaching the repository.

use camino::Utf8Path;

use crate::error::Failure;
use crate::git::{self, Git, linked};
use crate::infra::{fs, hash};

use super::Global;
use super::commit::has_git;
use super::instructions::{PATH, Source, shared_at};
use super::sync::{Moved, moved, skill_of};

type Skills = std::collections::BTreeMap<String, String>;

/// Stands for a skill, or the instructions, that changed after the last commit: it is not a git
/// object id, so it equals no id from any commit.
const UNCOMMITTED: &str = "not committed";

impl Global {
    /// What a sync would send, from what git already holds on this machine.
    /// `None` while no repository is linked.
    pub(super) fn pending(&self) -> Result<Option<Moved>, Failure> {
        let repo = self.layout.repo();
        if !linked::is_repository(&repo)? || linked::origin(&repo)?.is_none() {
            return Ok(None);
        }
        let head = linked::commit(&repo, "HEAD")?;
        let remote = linked::commit(&repo, linked::REMOTE_HEAD)?;
        let common = match (head.as_deref(), remote.as_deref()) {
            (Some(head), Some(remote)) => linked::common_ancestor(&repo, head, remote)?,
            _ => None,
        };
        let there = shared_at(&repo, common.as_deref())?;
        let theirs = shared_at(&repo, remote.as_deref())?;
        let mut here = shared_at(&repo, head.as_deref())?;
        self.correct(&mut here, &repo, head.as_deref())?;
        let mut waiting = moved(&there, &here);
        waiting.retain(|id, _| here.get(id) != theirs.get(id));
        // A sync that stopped leaves without a commit what may already be there,
        // on a branch that lacks the commit of the repository with it.
        if let Some(remote) = remote.as_deref()
            && common.as_deref() != Some(remote)
        {
            let mut arrived = Vec::new();
            for id in waiting.keys() {
                let uncommitted = here.get(id).is_some_and(|tree| tree == UNCOMMITTED);
                if !uncommitted || !theirs.contains_key(id) {
                    continue;
                }
                let path = if id == PATH {
                    PATH.to_owned()
                } else {
                    format!("skills/{id}")
                };
                if linked::on_disk_as(&repo, remote, &path)? {
                    arrived.push(id.clone());
                }
            }
            waiting.retain(|id, _| !arrived.contains(id));
        }
        Ok(Some(waiting))
    }

    /// Fold what has no commit yet into `here`, the way a sync would commit it.
    fn correct(
        &self,
        here: &mut Skills,
        repo: &Utf8Path,
        head: Option<&str>,
    ) -> Result<(), Failure> {
        let changed = git::System.changed_paths(repo)?;
        if changed.iter().any(|path| path == PATH) {
            match self.instructions_source() {
                Source::Plain => {
                    here.insert(PATH.to_owned(), UNCOMMITTED.to_owned());
                }
                Source::Absent => {
                    here.remove(PATH);
                }
                // No sync commits it, so nothing new is waiting.
                Source::Unsafe(_) | Source::Unreadable(_) => {}
            }
        }
        // A `.git` straight in `skills/` makes the sync commit nothing, so
        // nothing without a commit is waiting to be sent.
        if has_git(&self.layout.skills())? {
            return Ok(());
        }
        let tracked = head
            .map(|commit| linked::files(repo, commit))
            .transpose()?
            .unwrap_or_default();
        let kept = self.kept_here(&tracked)?;
        let indexed = linked::indexed(repo)?;
        for path in changed {
            let Some(id) = skill_of(&path) else {
                continue;
            };
            if id.starts_with('.') || kept.contains_key(id) {
                continue;
            }
            // A sync never sends the text of a `.env`, only that a tracked one
            // is gone: from the disk, or from git with the file left there. A
            // path through a file is gone too.
            if path.file_name() == Some(".env")
                && (!tracked.contains(&path)
                    || (indexed.contains(&path)
                        && matches!(fs::entry_id(&repo.join(&path)), Ok(Some(_)))))
            {
                continue;
            }
            let dir = self.layout.skills().join(id);
            // What cannot be looked into counts as content: saying too much is
            // waiting is better than hiding what is.
            let present = fs::is_real_dir(&dir)? && !hash::holds_nothing(&dir).unwrap_or(false);
            if present {
                here.insert(id.to_owned(), UNCOMMITTED.to_owned());
            } else {
                here.remove(id);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/global/pending.rs"]
mod tests;
