//! The global skills and instructions a file tool may edit.

use camino::{Utf8Path, Utf8PathBuf};

use super::set::{canonicalize_lenient, within};
use crate::domain::guard::GuardDecision;
use crate::store::layout::GlobalLayout;

#[derive(Debug)]
pub(super) struct GlobalSkills {
    roots: Vec<Utf8PathBuf>,
    skills: Option<Utf8PathBuf>,
    /// A link here or in the parent folder would open whatever it points to.
    instructions: Option<Utf8PathBuf>,
    downloads: Utf8PathBuf,
    guarded_profile: Vec<Utf8PathBuf>,
}

impl GlobalSkills {
    pub(super) fn at(home: &Utf8Path) -> Self {
        let layout = GlobalLayout::at(home);
        let root = canonicalize_lenient(layout.root());
        let repo = canonicalize_lenient(&layout.repo());
        let raw_skills = layout.skills();
        let real_skills = canonicalize_lenient(&raw_skills);
        let skills = (!raw_skills.is_symlink()).then(|| canonicalize_lenient(&raw_skills));
        let raw_instructions = layout.instructions();
        let linked = raw_instructions
            .parent()
            .into_iter()
            .chain([raw_instructions.as_path()])
            .any(Utf8Path::is_symlink);
        let instructions = (!linked)
            .then(|| canonicalize_lenient(&raw_instructions))
            .filter(|path| !path.as_str().is_empty());
        let downloads = canonicalize_lenient(&layout.all_downloads());
        let mut guarded_profile = vec![canonicalize_lenient(&layout.root().join("profile"))];
        if crate::store::harness_profile::state::restricted(&layout)
            && let Ok(Some(active)) =
                crate::store::harness_profile::receipt::read_installed(&layout)
        {
            guarded_profile.extend(
                active
                    .receipt
                    .targets
                    .iter()
                    .filter(|target| {
                        target.kind != crate::store::harness_profile::receipt::Kind::Skill
                    })
                    .map(|target| canonicalize_lenient(&target.path)),
            );
        }
        let roots = [root, repo, real_skills, downloads.clone()]
            .into_iter()
            .filter(|path| !path.as_str().is_empty())
            .collect();
        Self {
            roots,
            skills,
            instructions,
            downloads,
            guarded_profile,
        }
    }

    pub(super) fn contains(&self, path: &Utf8Path) -> bool {
        self.roots.iter().any(|root| within(path, root)) || self.profile_protected(path)
    }

    pub(super) fn can_write(&self, path: &Utf8Path) -> bool {
        let skill = self
            .skills
            .as_deref()
            .is_some_and(|skills| within(path, skills));
        (skill || self.instructions_file() == Some(path))
            && !self.profile_protected(path)
            && !super::set::is_layered_provider_config(path)
    }

    pub(super) fn profile_protected(&self, path: &Utf8Path) -> bool {
        self.guarded_profile.iter().any(|root| within(path, root))
    }

    pub(super) fn profile_paths(&self) -> &[Utf8PathBuf] {
        &self.guarded_profile
    }

    pub(super) fn skills_root(&self) -> Option<&Utf8Path> {
        self.skills.as_deref()
    }

    pub(super) fn instructions_file(&self) -> Option<&Utf8Path> {
        self.instructions.as_deref()
    }

    pub(super) fn downloaded_id<'a>(&self, path: &'a Utf8Path) -> Option<&'a str> {
        let relative = path.strip_prefix(&self.downloads).ok()?;
        let mut components = relative.components();
        let id = components.next()?.as_str();
        (!id.is_empty()).then_some(id)
    }
}

pub(super) fn for_write(writes: bool, home: Option<&Utf8Path>) -> Option<GlobalSkills> {
    writes.then(|| home.map(GlobalSkills::at)).flatten()
}

pub(super) fn allows_call(
    skills: Option<&GlobalSkills>,
    targets: &[Utf8PathBuf],
    writes: bool,
    has_set: bool,
    relative_denial: bool,
) -> bool {
    !has_set
        && !relative_denial
        && writes
        && !targets.is_empty()
        && skills.is_some_and(|skills| targets.iter().all(|target| skills.can_write(target)))
}

pub(super) fn add_detach_guidance(
    decision: &mut GuardDecision,
    skills: Option<&GlobalSkills>,
    targets: &[Utf8PathBuf],
) {
    let (GuardDecision::Deny { reason }, Some(skills)) = (decision, skills) else {
        return;
    };
    if let Some(id) = targets
        .iter()
        .find_map(|target| skills.downloaded_id(target))
    {
        *reason = format!(
            "{reason}; `{id}` is a skill from GitHub, so its content is not edited in place; `{}` makes it the user's own, to edit",
            crate::action::global::command("detach", id)
        );
    }
}
