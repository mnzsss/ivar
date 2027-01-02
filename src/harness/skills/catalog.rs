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

/// A file one skill ships from the source directory of another, so the
/// installed skill works from its own bundled references.
macro_rules! shared_skill_file {
    ($path:literal, from $dir:literal) => {
        SkillFile {
            path: $path,
            content: include_str!(concat!($dir, "/", $path)),
        }
    };
}

const SKILLS: &[ShippedSkill] = &[
    ShippedSkill {
        id: "schedule-agent",
        files: &[skill_file!("ivar-schedule-agent", "SKILL.md")],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "review-automations",
        files: &[
            skill_file!("ivar-review-automations", "SKILL.md"),
            skill_file!(
                "ivar-review-automations",
                "references/continuous-detection-agent.md"
            ),
        ],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "reflect-memory",
        files: &[skill_file!("ivar-reflect-memory", "SKILL.md")],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "meditate-memory",
        files: &[
            skill_file!("ivar-meditate-memory", "SKILL.md"),
            skill_file!("ivar-meditate-memory", "references/curation.md"),
            skill_file!("ivar-meditate-memory", "references/periodic-agent.md"),
            skill_file!("ivar-meditate-memory", "references/report-state.sh"),
        ],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "save-feature-progress",
        files: &[skill_file!("ivar-save-feature-progress", "SKILL.md")],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "audit-context-rules",
        files: &[skill_file!("ivar-audit-context-rules", "SKILL.md")],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "configure-models",
        files: &[skill_file!("ivar-configure-models", "SKILL.md")],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "deliver-feature",
        files: &[skill_file!("ivar-deliver-feature", "SKILL.md")],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "diagnose-hall",
        files: &[skill_file!("ivar-diagnose-hall", "SKILL.md")],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "execute-approved-plan",
        files: &[
            skill_file!("ivar-execute-approved-plan", "SKILL.md"),
            skill_file!("ivar-execute-approved-plan", "references/subagent.md"),
            skill_file!("ivar-execute-approved-plan", "references/model-routing.md"),
            skill_file!(
                "ivar-execute-approved-plan",
                "references/codex-cli-review.md"
            ),
            skill_file!(
                "ivar-execute-approved-plan",
                "references/writer-recovery.md"
            ),
        ],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "investigate-problems-and-scope-changes",
        files: &[skill_file!(
            "ivar-investigate-problems-and-scope-changes",
            "SKILL.md"
        )],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "record-feedback",
        files: &[skill_file!("ivar-record-feedback", "SKILL.md")],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "plan-feature",
        files: &[
            skill_file!("ivar-plan-feature", "SKILL.md"),
            skill_file!("ivar-plan-feature", "references/plan-template.md"),
            skill_file!("ivar-plan-feature", "references/packet-brief.md"),
            skill_file!("ivar-plan-feature", "references/task-template.md"),
            shared_skill_file!("references/model-routing.md", from "ivar-execute-approved-plan"),
            shared_skill_file!("references/codex-cli-review.md", from "ivar-execute-approved-plan"),
            shared_skill_file!("references/writer-recovery.md", from "ivar-execute-approved-plan"),
        ],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "plan-linear-issue",
        files: &[
            skill_file!("ivar-plan-linear-issue", "SKILL.md"),
            skill_file!("ivar-plan-linear-issue", "references/linear.md"),
        ],
        legacy_sha256: None,
    },
    ShippedSkill {
        id: "coordinate-subfeatures",
        files: &[
            skill_file!("ivar-coordinate-subfeatures", "SKILL.md"),
            skill_file!("ivar-coordinate-subfeatures", "references/child-planner.md"),
            skill_file!("ivar-coordinate-subfeatures", "references/state.md"),
        ],
        legacy_sha256: None,
    },
];
