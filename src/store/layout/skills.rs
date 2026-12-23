use super::*;

impl Layout {
    /// `<hall>/.ivar/skills/` — hall-scoped skills. Committed.
    #[must_use]
    pub fn hall_skills(&self) -> Utf8PathBuf {
        self.ivar_dir().join("skills")
    }

    /// Local skills that never enter the hall's git repo.
    ///
    /// The `.gitignore` is `.ivar/*` + `!.ivar/skills/` + `!.ivar/setups/` +
    /// `!.ivar/scripts/`, so any new directory here is gitignored by default.
    #[must_use]
    pub fn hall_skills_local(&self) -> Utf8PathBuf {
        self.ivar_dir().join("skills-local")
    }

    /// `<hall>/.ivar/skills-staging/` — where a downloaded skill is put
    /// together before it moves into one of the two roots. Gitignored by the
    /// `.ivar/*` line, and beside the roots because a rename cannot cross
    /// filesystems.
    #[must_use]
    pub fn skills_staging(&self) -> Utf8PathBuf {
        self.ivar_dir().join("skills-staging")
    }
}
