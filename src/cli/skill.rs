use clap::{Args, Subcommand};

use crate::action::skill::{
    add as skill_add, create as skill_create, detach as skill_detach, remove as skill_remove,
    toggle as skill_toggle, update as skill_update,
};

/// The `ivar skill` surface: the hall's shared skills directory.
#[derive(Debug, Subcommand)]
pub enum SkillCommand {
    /// List the skills in the hall's shared skills directory, and the global ones.
    List(ScopeArgs),
    /// Scaffold a SKILL.md and refresh open sessions according to their profiles.
    ///
    /// Name the task so an agent can identify it from the name alone.
    /// Describe when to select the skill. Write the steps and checks in the body.
    Create(SkillCreateArgs),
    /// Install an external skill from a git repo.
    Add(SkillAddArgs),
    /// Update external skills to their tracked ref.
    Update(SkillUpdateArgs),
    /// Remove a skill from the hall's shared skills directory.
    Remove(SkillRemoveArgs),
    /// Convert an external skill into an authored (local) skill.
    Detach(SkillDetachArgs),
    /// Turn a skill back on, so sessions carry it again.
    Enable(SkillToggleArgs),
    /// Turn a skill off without deleting it: sessions no longer carry it, and
    /// any hall-root link ivar recorded for it is removed, until it is enabled
    /// again. The choice is personal (`.ivar/skills-local/disabled.json`).
    Disable(SkillToggleArgs),
    /// Reconcile the hall-root skill links. By default the root holds none:
    /// hall skills reach a session through its own view dir, so the links an
    /// earlier ivar created are removed. With `skills.expose_at_root: true` in
    /// `ivar.json`, every enabled hall skill is linked in the root skill dir of
    /// each configured provider that has one (`.claude/skills`,
    /// `.agents/skills`), so a thread opened at the root without a session sees
    /// it. ivar never overwrites a path it did not create: a link that already
    /// points at the skill is adopted, anything else is reported as
    /// `skill.sync.root_conflict`. The links are excluded in `.git/info/exclude`
    /// and never committed. When something changed, `.ivar/skills/state.json`
    /// is committed as `chore(skills): Sync hall skills`, then every other
    /// pending hall change as `chore(hall): Sync pending hall changes`, and the
    /// branch is pushed; `.ivar/skills-local/` is never committed.
    /// `auto_commit: false` in `ivar.json` turns all of that off and
    /// `auto_push: false` only the push. A hall sync that cannot finish is a
    /// warning and never changes the exit code.
    /// With `-g`, exchange the global skills with the repository linked by `ivar init -g --origin <url>` instead.
    Sync(ScopeArgs),
    /// Show skill installation state — which are external, authored, or stale.
    Status(ScopeArgs),
    /// Health diagnostics for skills: find broken links, missing refs, and
    /// suggest fix_actions. A hand-made hall-root link into `.ivar/skills` is
    /// reported as `skill.root_link_unmanaged`: it exposes the skill to every
    /// profile. With `skills.expose_at_root` on, the links ivar manages are not
    /// reported, and a missing one is `skill.root_link_missing`. The problems
    /// of the global skills are listed too, after the hall's.
    Doctor(ScopeArgs),
}

/// Which skills a command acts on.
#[derive(Debug, Clone, Copy, Args)]
pub struct ScopeArgs {
    /// Act on the global skills instead of a hall's: yours, in every folder of
    /// this machine.
    #[arg(short = 'g', long)]
    pub global: bool,
}

/// Arguments for `ivar skill create`.
#[derive(Debug, Args)]
pub struct SkillCreateArgs {
    /// The skill's id — one path segment, unique across both skills roots.
    pub id: String,
    /// When to use the skill and when to skip it.
    #[arg(long)]
    pub description: String,
    /// Create it in the hall's committed skills directory, shared with
    /// everyone who clones the hall. Without this it stays personal to you.
    #[arg(long)]
    pub hall: bool,
    #[command(flatten)]
    pub scope: ScopeArgs,
}

/// Arguments for `ivar skill add`.
#[derive(Debug, Args)]
pub struct SkillAddArgs {
    /// The skill source: owner/repo, https://github.com/owner/repo, or
    /// https://github.com/owner/repo/tree/<ref>/<path>.
    pub repo: String,
    /// A sub-path inside the repo: one skill's folder, or a folder of skills.
    #[arg(long)]
    pub path: Option<String>,
    /// A git ref (branch, tag, or sha) to pin the skill to.
    #[arg(long)]
    pub r#ref: Option<String>,
    /// Install only the skills in this category; repeat for several. A repo
    /// that groups its skills in categories asks when this is omitted, and
    /// fails when nobody can be asked.
    #[arg(long = "category", value_name = "NAME")]
    pub categories: Vec<String>,
    /// Scope every installed skill to this repo of the hall; repeat for
    /// several. Without it the skills are hall-wide.
    #[arg(long = "repos", value_name = "REPO")]
    pub repos: Vec<String>,
    /// Install into the hall's committed skills directory, shared with
    /// everyone who clones the hall. Without this it stays personal to you.
    #[arg(long)]
    pub hall: bool,
    #[command(flatten)]
    pub scope: ScopeArgs,
}

/// Arguments for `ivar skill update`.
#[derive(Debug, Args)]
pub struct SkillUpdateArgs {
    /// Which external skills to update; updates all when omitted.
    pub skills: Vec<String>,
    #[command(flatten)]
    pub scope: ScopeArgs,
}

/// Arguments for `ivar skill remove`.
#[derive(Debug, Args)]
pub struct SkillRemoveArgs {
    /// The skill's id to remove.
    pub skill: String,
    #[command(flatten)]
    pub scope: ScopeArgs,
}

/// Arguments for `ivar skill detach`.
#[derive(Debug, Args)]
pub struct SkillDetachArgs {
    /// The external skill's id to convert into an authored skill.
    pub skill: String,
    #[command(flatten)]
    pub scope: ScopeArgs,
}

impl From<SkillCreateArgs> for skill_create::CreateInput {
    fn from(args: SkillCreateArgs) -> Self {
        let SkillCreateArgs {
            id,
            description,
            hall,
            scope: _,
        } = args;
        Self {
            id,
            description,
            hall,
        }
    }
}

impl From<SkillAddArgs> for skill_add::AddInput {
    fn from(args: SkillAddArgs) -> Self {
        let SkillAddArgs {
            repo,
            path,
            r#ref,
            categories,
            repos,
            hall,
            scope: _,
        } = args;
        Self {
            repo,
            path,
            ref_: r#ref,
            categories,
            repos,
            hall,
        }
    }
}

impl From<SkillUpdateArgs> for skill_update::UpdateInput {
    fn from(args: SkillUpdateArgs) -> Self {
        let SkillUpdateArgs { skills, scope: _ } = args;
        Self { skills }
    }
}

impl From<SkillRemoveArgs> for skill_remove::RemoveInput {
    fn from(args: SkillRemoveArgs) -> Self {
        let SkillRemoveArgs { skill, scope: _ } = args;
        Self { skill }
    }
}

impl From<SkillRemoveArgs> for crate::action::global::RemoveInput {
    fn from(args: SkillRemoveArgs) -> Self {
        Self { skill: args.skill }
    }
}

impl From<SkillDetachArgs> for skill_detach::DetachInput {
    fn from(args: SkillDetachArgs) -> Self {
        let SkillDetachArgs { skill, scope: _ } = args;
        Self { skill }
    }
}

/// Arguments for `ivar skill enable` and `ivar skill disable`.
#[derive(Debug, Args)]
pub struct SkillToggleArgs {
    /// The skill's id, from either skills root.
    pub skill: String,
    #[command(flatten)]
    pub scope: ScopeArgs,
}

impl From<SkillToggleArgs> for skill_toggle::ToggleInput {
    fn from(args: SkillToggleArgs) -> Self {
        let SkillToggleArgs { skill, scope: _ } = args;
        Self { skill }
    }
}
