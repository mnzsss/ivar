//! The shipped skill catalog: every official workflow skill, embedded at
//! compile time, paired with the legacy fingerprint of the skill it supersedes.
//!
//! The catalog is the *source*; reconciliation lives in
//! [`super`]'s `materialise` / `remove` / `inspect`. This file owns only the
//! declarative data and its accessors.

/// One file of a shipped skill, relative to the skill directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkillFile {
    /// The path inside `ivar-<id>/`, e.g. `SKILL.md` or `references/x.md`.
    pub path: &'static str,
    /// The file's content, embedded at compile time.
    pub content: &'static str,
}

/// One shipped workflow skill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShippedSkill {
    /// The skill's id — the `<id>` in `ivar-<id>/SKILL.md` and in `/ivar-<id>`.
    pub id: &'static str,
    /// Every file the skill ships, including `SKILL.md`.
    pub files: &'static [SkillFile],
    /// SHA-256 of the legacy skill file this id supersedes (if any).
    pub legacy_sha256: Option<&'static str>,
}

impl ShippedSkill {
    /// The content of the skill's `SKILL.md`.
    #[must_use]
    pub fn skill_md(self) -> &'static str {
        self.files
            .iter()
            .find(|file| file.path == "SKILL.md")
            .map_or("", |file| file.content)
    }

    /// The directory name this skill materialises into: `ivar-<id>`.
    #[must_use]
    pub fn skill_dir_name(self) -> String {
        format!("ivar-{}", self.id)
    }

    /// The relative path to the skill file: `ivar-<id>/SKILL.md`.
    #[must_use]
    pub fn skill_file_rel_path(self) -> String {
        format!("ivar-{}/SKILL.md", self.id)
    }

    /// The legacy directory name this skill supersedes: `<id>`.
    #[must_use]
    pub fn legacy_dir_name(self) -> String {
        self.id.to_owned()
    }
}

/// Every shipped workflow skill, in a stable order.
pub const fn catalog() -> &'static [ShippedSkill] {
    SKILLS
}

macro_rules! skill_file {
    ($dir:literal, $path:literal) => {
        SkillFile {
            path: $path,
            content: include_str!(concat!($dir, "/", $path)),
        }
    };
}

const SKILLS: &[ShippedSkill] = &[
    ShippedSkill {
        id: "agent",
        files: &[skill_file!("ivar-agent", "SKILL.md")],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "automate",
        files: &[
            skill_file!("ivar-automate", "SKILL.md"),
            skill_file!("ivar-automate", "references/continuous-detection-agent.md"),
        ],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "checkpoint",
        files: &[skill_file!("ivar-checkpoint", "SKILL.md")],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "context",
        files: &[skill_file!("ivar-context", "SKILL.md")],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "deliver",
        files: &[skill_file!("ivar-deliver", "SKILL.md")],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "doctor",
        files: &[skill_file!("ivar-doctor", "SKILL.md")],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "execute",
        files: &[
            skill_file!("ivar-execute", "SKILL.md"),
            skill_file!("ivar-execute", "references/subagent.md"),
        ],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "explore",
        files: &[skill_file!("ivar-explore", "SKILL.md")],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "feedback",
        files: &[skill_file!("ivar-feedback", "SKILL.md")],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "plan",
        files: &[
            skill_file!("ivar-plan", "SKILL.md"),
            skill_file!("ivar-plan", "references/plan-template.md"),
            skill_file!("ivar-plan", "references/packet-brief.md"),
            skill_file!("ivar-plan", "references/task-template.md"),
        ],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "subfeatures",
        files: &[
            skill_file!("ivar-subfeatures", "SKILL.md"),
            skill_file!("ivar-subfeatures", "references/child-planner.md"),
            skill_file!("ivar-subfeatures", "references/state.md"),
        ],
        legacy_sha256: None,
    },
];
