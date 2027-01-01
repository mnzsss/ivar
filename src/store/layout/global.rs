//! Every path of the global skills, computed from the home directory.
//!
//! ```text
//! ~/.ivar/global/
//!   repo/skills/<id>/SKILL.md     a skill the person wrote, or a pointer to GitHub.
//!                                 `repo/` is what `ivar skill sync -g` synchronises.
//!   repo/instructions/AGENTS.md   the instructions every chosen agent reads
//!   downloads/<id>/<commit>/      the content a pointer names
//!   downloads/<id>/<commit>.hash  the content hash and repository path when downloaded
//!   settings/config.json          the agents and the disabled skills of this machine
//!   staging/                      what is not finished yet
//!   lock                          held by a command that changes anything here
//! ```
//!
//! No path of a hall is inside `.ivar/global/`, so a hall at the home
//! directory shares nothing with it.

use camino::{Utf8Path, Utf8PathBuf};

use super::IVAR_DIR;

/// The paths of one person's global skills.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalLayout {
    root: Utf8PathBuf,
}

impl GlobalLayout {
    /// The global skills of the person whose home directory is `home`.
    #[must_use]
    pub fn at(home: &Utf8Path) -> Self {
        Self {
            root: home.join(IVAR_DIR).join("global"),
        }
    }

    #[must_use]
    pub fn root(&self) -> &Utf8Path {
        &self.root
    }

    /// The global repository: a git repository once an address is linked.
    #[must_use]
    pub fn repo(&self) -> Utf8PathBuf {
        self.root.join("repo")
    }

    /// The folder of the repository ivar manages.
    #[must_use]
    pub fn skills(&self) -> Utf8PathBuf {
        self.repo().join("skills")
    }

    #[must_use]
    pub fn skill(&self, id: &str) -> Utf8PathBuf {
        self.skills().join(id)
    }

    /// The global instructions. Not at the root of the repository, where an
    /// `AGENTS.md` documents the repository itself.
    #[must_use]
    pub fn instructions(&self) -> Utf8PathBuf {
        self.repo().join("instructions").join("AGENTS.md")
    }

    #[must_use]
    pub fn all_downloads(&self) -> Utf8PathBuf {
        self.root.join("downloads")
    }

    /// Every downloaded version of `id`.
    #[must_use]
    pub fn downloads(&self, id: &str) -> Utf8PathBuf {
        self.all_downloads().join(id)
    }

    /// `id` as it is at `commit`.
    #[must_use]
    pub fn download(&self, id: &str, commit: &str) -> Utf8PathBuf {
        self.downloads(id).join(commit)
    }

    /// The hash [`Self::download`] had when it was downloaded.
    #[must_use]
    pub fn download_hash(&self, id: &str, commit: &str) -> Utf8PathBuf {
        self.downloads(id).join(format!("{commit}.hash"))
    }

    #[must_use]
    pub fn config(&self) -> Utf8PathBuf {
        self.settings().join("config.json")
    }

    /// Stable parent for atomic config replacement inside a session.
    #[must_use]
    pub fn settings(&self) -> Utf8PathBuf {
        self.root.join("settings")
    }

    /// Where a skill is put together before it moves into place.
    #[must_use]
    pub fn staging(&self) -> Utf8PathBuf {
        self.root.join("staging")
    }

    #[must_use]
    pub fn lock(&self) -> Utf8PathBuf {
        self.root.join("lock")
    }
}
