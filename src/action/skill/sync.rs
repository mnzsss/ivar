//! `ivar skill sync` — keep the hall-root skill links ivar made in step with
//! the hall.
//!
//! Hall skills are delivered in a session's view dir
//! (`action::session::repo_skills`), filtered by its profile. A harness reads
//! the root's skill dirs whatever the profile says, so by default the root
//! holds no hall skill: planning against no declared skill turns every link
//! ivar recorded there into an orphan, removed through the renderer
//! (`store::render::remove`) only while it is still what ivar made, and its
//! record dropped (`store::skill::write`). A path ivar did not record stays.
//!
//! With `skills.expose_at_root` on, every enabled, hall-wide skill gets a link
//! in the root skill dir of each configured provider that has one (Claude,
//! Codex), so a thread opened at the root without a session sees it. ivar
//! never overwrites a path it did not create: a link that already points at the
//! skill is adopted (recorded, not rewritten), anything else is a
//! `skill.sync.root_conflict` warning. Each link is excluded locally in
//! `.git/info/exclude`: it is absolute, so it is personal to this clone.
//!
//! Best-effort per target: a step that fails becomes a [`Warning`] and does
//! NOT abort the remaining steps. Idempotent — running twice produces no
//! further changes.

use std::time::{SystemTime, UNIX_EPOCH};

use camino::Utf8PathBuf;
use serde::Serialize;

use crate::action::Ctx;
use crate::action::hall::{OperationCommit, SyncRequest, Trigger, sync_hall};
use crate::domain::skill::SkillRoot;
use crate::domain::skill_sync::{
    Action, InstallationEntry, PlanOptions, ProviderEntry, State, Step, Target, TargetId,
};
use crate::error::{Failure, Outcome, Report, Warning, WriteHuman};
use crate::git;
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::render::{self, Error as RenderError};
use crate::store::skill;

use super::super::read_manifest;
use super::enumerate;
use super::exclude::{exclude_before_linking, exclude_file, recorded_paths, write_exclude};
use super::root_links::{build_root_targets, exposed_skills, exposed_targets, is_ours};

/// What `ivar skill sync` did.
#[derive(Debug, Clone, Serialize)]
pub struct SyncOutcome {
    /// The hall root this ran against.
    pub root: camino::Utf8PathBuf,
    /// Number of steps executed (create / update / remove).
    pub steps: u64,
}

impl WriteHuman for SyncOutcome {
    fn write_human(&self, w: &mut impl std::io::Write) -> std::io::Result<()> {
        writeln!(
            w,
            "Synced {} step{}.",
            self.steps,
            if self.steps == 1 { "" } else { "s" }
        )
    }
}

/// Reconcile the hall-root skill links: create what `skills.expose_at_root`
/// asks for, remove the links ivar recorded that it no longer does, leaving
/// anything ivar did not create.
///
/// Offline-only — no remote fetch. Returns a [`Report`] containing the number
/// of steps executed and any per-step warnings.
pub fn sync(ctx: &Ctx) -> Outcome<SyncOutcome> {
    let layout = crate::action::global::hall_to_change(ctx, "sync")?;
    let manifest = read_manifest(&layout)?;
    let mut warnings = Vec::new();
    warnings.extend(super::profile_filter_warnings(&manifest));
    let (steps, written) = reconcile_with_paths(&layout, &manifest, &mut warnings)?;
    if steps > 0 {
        warnings.extend(sync_changes(&layout, &written));
    }
    warnings.extend(super::refresh_live_sessions(&layout, &manifest).1);
    let outcome = SyncOutcome {
        root: layout.root().to_path_buf(),
        steps,
    };
    Ok(if warnings.is_empty() {
        Report::new(outcome)
    } else {
        Report::with_warnings(outcome, warnings)
    })
}

/// Commit the hall's skill state and the plan's destinations as
/// `chore(skills): Sync hall skills`, then everything else pending, and push.
///
/// Never fails the sync: whatever could not be done is a warning.
pub(crate) fn sync_changes(layout: &Layout, paths: &[Utf8PathBuf]) -> Vec<Warning> {
    sync_hall(
        layout,
        &git::System,
        &SyncRequest {
            trigger: Trigger::Automatic,
            operation: Some(OperationCommit {
                paths,
                message: "chore(skills): Sync hall skills",
            }),
        },
    )
    .into_operation_warnings()
}

pub(crate) fn reconcile(
    layout: &Layout,
    manifest: &Manifest,
    warnings: &mut Vec<Warning>,
) -> Result<u64, Failure> {
    reconcile_with_paths(layout, manifest, warnings).map(|(steps, _)| steps)
}

/// [`reconcile`], plus what it may have written that is committed: the hall's
/// `state.json`. The personal root's state file (`.ivar/skills-local/`) is never
/// in it, nor is any link.
pub(crate) fn reconcile_with_paths(
    layout: &Layout,
    manifest: &Manifest,
    warnings: &mut Vec<Warning>,
) -> Result<(u64, Vec<Utf8PathBuf>), Failure> {
    let (skills, enumerate_warnings) =
        enumerate::enumerate_both(&layout.hall_skills(), &layout.hall_skills_local())?;
    warnings.extend(enumerate_warnings);
    let disabled = skill::read_disabled(layout.root())?;
    let skills = enumerate::enabled(skills, &disabled);
    warnings.extend(enumerate::unknown_repo_warnings(&skills, manifest));
    let hall_state = read_state(layout, SkillRoot::Hall);
    let local_state = read_state(layout, SkillRoot::Local);
    let mut state = merge_states(&hall_state, &local_state);
    // A link is absolute and personal to this clone, so none may be made
    // where git cannot be told to ignore it: without the exclude file, links
    // are neither created nor adopted.
    let exclude = exclude_file(layout);
    if let Err(why) = &exclude {
        warnings.push(Warning::new(
            "skill.sync.exclude_failed",
            layout.root().to_string(),
            format!("{why}; hall-root skill links are not created, so they cannot be committed"),
        ));
    }

    let available = super::available_targets(manifest);
    // Off (or absent): no skill is declared, so every recorded link is an
    // orphan. On: the enabled hall-wide skills are declared at the root
    // targets, and only those.
    let expose = manifest.expose_skills_at_root();
    let root_targets = if expose {
        exposed_targets(&available)
    } else {
        Vec::new()
    };
    let skills = if expose {
        exposed_skills(skills)
    } else {
        Vec::new()
    };
    let (targets, adopted) = build_root_targets(
        layout,
        &skills,
        &root_targets,
        &mut state,
        exclude.is_ok(),
        warnings,
    );
    let mut steps = crate::domain::skill_sync::plan_with_options(
        &skills,
        &targets,
        &state,
        &root_targets,
        &PlanOptions::default(),
    );
    // Recorded paths may be hall-relative (`.claude/skills/x`); a remove
    // must never resolve against the process cwd.
    for step in &mut steps {
        if step.action == Action::Remove {
            step.target = layout.root().join(&step.target);
        }
    }

    exclude_before_linking(
        layout,
        exclude.as_ref().map(Option::as_ref),
        &state,
        &mut steps,
        warnings,
    );

    // Only a link ivar created is removed: a recorded path that is no longer
    // the symlink ivar made is the user's now. Its record goes, the path stays.
    let forgotten = forget_replaced_links(&mut steps, &mut state) | adopted;

    let executed_successfully = execute_steps(&steps, warnings);
    if !steps.is_empty() || forgotten {
        persist_sync_state(
            PersistContext {
                layout,
                hall_state: &hall_state,
                local_state: &local_state,
                merged_state: &state,
                skills: &skills,
                targets: &targets,
            },
            &steps,
            &executed_successfully,
            warnings,
        );
    }
    remove_emptied_skill_dirs(layout, &available, warnings);

    let changed = steps
        .iter()
        .zip(&executed_successfully)
        .filter(|(step, ok)| **ok && step.action != Action::Unchanged)
        .count() as u64;
    if let Ok(Some(file)) = &exclude {
        let paths = [SkillRoot::Hall, SkillRoot::Local]
            .into_iter()
            .flat_map(|root| recorded_paths(&read_state(layout, root)))
            .collect();
        write_exclude(file, paths, warnings);
    }
    // The links are not in it: each is absolute and personal to this clone,
    // and the exclude keeps git from picking them up.
    Ok((
        changed,
        vec![skill::state_path(layout.root(), SkillRoot::Hall)],
    ))
}

// -- helpers ------------------------------------------------------------------

/// Take out of `steps` every removal whose target is no longer what ivar
/// recorded (a symlink to the recorded source, or, for a copy, a real
/// directory) and drop its record from `state`. A path that is already gone
/// is still removed, which only clears its record. Whether any record was
/// dropped.
fn forget_replaced_links(steps: &mut Vec<Step>, state: &mut State) -> bool {
    let mut forgotten = false;
    steps.retain(|step| {
        if step.action != Action::Remove {
            return true;
        }
        // For an undeclared skill the step's source is the recorded one.
        let ours = is_ours(&step.target, &step.source, step.mode);
        if !ours {
            remove_provider_entry(state, step);
            forgotten = true;
        }
        ours
    });
    forgotten
}

// Execute best-effort: failures become warnings, never abort.
// Returns a boolean flag per step indicating whether execution succeeded.
fn execute_steps(steps: &[Step], warnings: &mut Vec<Warning>) -> Vec<bool> {
    let mut success = Vec::with_capacity(steps.len());
    for step in steps {
        match execute_step(step) {
            Ok(()) => success.push(true),
            Err(e) => {
                success.push(false);
                warnings.push(Warning::new(
                    "skill.sync.step_failed",
                    format!("{}@{}", step.skill, step.target),
                    Failure::from(e).what,
                ));
            }
        }
    }
    success
}

#[derive(Copy, Clone)]
struct PersistContext<'a> {
    layout: &'a Layout,
    hall_state: &'a State,
    local_state: &'a State,
    merged_state: &'a State,
    skills: &'a [crate::domain::skill::Skill],
    targets: &'a [Target],
}

fn persist_sync_state(
    ctx: PersistContext<'_>,
    steps: &[Step],
    executed_successfully: &[bool],
    warnings: &mut Vec<Warning>,
) {
    let mut new_state = ctx.merged_state.clone();
    for (step, &succeeded) in steps.iter().zip(executed_successfully) {
        if !succeeded {
            continue;
        }
        match step.action {
            Action::Create | Action::Update => {
                let hash = ctx
                    .targets
                    .iter()
                    .find(|t| t.skill == step.skill && t.id == step.target_id)
                    .map(|t| t.source_hash.clone())
                    .unwrap_or_default();
                update_state_entry(&mut new_state, step, &hash);
            }
            Action::Remove => remove_provider_entry(&mut new_state, step),
            Action::Unchanged => {}
        }
    }
    // Split the merged state back out, one file per root. This is the
    // whole reason the states are separate: `.ivar/skills/` is un-ignored
    // by the hall's `.gitignore`, so anything recorded there is committed.
    // A personal skill's id must never reach it.
    for (root, initial_state) in [
        (SkillRoot::Hall, ctx.hall_state),
        (SkillRoot::Local, ctx.local_state),
    ] {
        let split = split_state(&new_state, ctx.skills, root, initial_state);
        let path = skill::state_path(ctx.layout.root(), root);
        if split.installations.is_empty() {
            // Nothing left for this root — drop the file rather than leave
            // an empty one, so `read` answers `None` (nothing installed).
            let _ = fs::remove_path(&path);
            continue;
        }
        if let Err(e) = skill::write(ctx.layout.root(), root, &split) {
            warnings.push(Warning::new(
                "skill.sync.state_write_failed",
                path.to_string(),
                Failure::from(e).what,
            ));
        }
    }
}

/// Read one root's recorded state, treating an unreadable file as empty.
///
/// A missing state file is the normal case for a hall with no personal
/// skills, and for every hall before its first sync.
fn read_state(layout: &Layout, root: SkillRoot) -> State {
    skill::read(layout.root(), root)
        .unwrap_or_default()
        .unwrap_or_default()
}

/// Merge two roots' states into the single view the planner expects.
///
/// Ids cannot clash: `enumerate_both` refuses an id declared in both roots,
/// so no entry can be shadowed here.
fn merge_states(hall: &State, local: &State) -> State {
    let mut merged = hall.clone();
    merged.installations.extend(
        local
            .installations
            .iter()
            .map(|(k, v)| (k.clone(), v.clone())),
    );
    merged
}

/// Take the entries belonging to one root out of the merged state.
///
/// A skill that is no longer declared in either root has no `SkillRoot` to
/// consult, so its entry is attributed to the root whose state file already
/// records it — that is where the delete has to be written.
fn split_state(
    merged: &State,
    skills: &[crate::domain::skill::Skill],
    root: SkillRoot,
    initial_state: &State,
) -> State {
    let mut out = State::default();
    for (id, entry) in &merged.installations {
        let owner = skills
            .iter()
            .find(|skill| skill.id.as_str() == id)
            .map(|skill| skill.root);
        let belongs_here = match owner {
            Some(o) => o == root,
            None => initial_state.installations.contains_key(id),
        };
        if belongs_here {
            out.installations.insert(id.clone(), entry.clone());
        }
    }
    out
}

/// Execute a single sync step.
fn execute_step(step: &Step) -> Result<(), RenderError> {
    match step.action {
        Action::Create => render::render(step),
        Action::Update => {
            // The planner only updates a real directory when it is the copy an
            // earlier ivar made, still the same as the skill.
            if let Ok(fs::SymlinkTarget::NotASymlink) = fs::read_symlink(&step.target) {
                render::remove(step)?;
            }
            render::render(step)
        }
        Action::Remove => render::remove(step),
        Action::Unchanged => Ok(()),
    }
}

/// Update the installation state for a skill after a Create or Update step.
pub(super) fn update_state_entry(state: &mut State, step: &Step, source_hash: &str) {
    let iso = format!(
        "{}Z",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    );
    let provider = ProviderEntry {
        target_path: skill::target_path(step.target_id, step.skill.as_str()),
        rendered_hash: source_hash.to_owned(),
        linked_at: iso.clone(),
        mode: Some(step.mode),
    };
    let entry = state
        .installations
        .entry(step.skill.as_str().to_owned())
        .or_insert_with(|| InstallationEntry {
            source_path: step.source.clone(),
            source_hash: source_hash.to_owned(),
            installed_at: iso.clone(),
            commit_sha: None,
            providers: std::collections::HashMap::new(),
        });
    entry.source_path = step.source.clone();
    source_hash.clone_into(&mut entry.source_hash);
    entry.installed_at.clone_from(&iso);
    entry.providers.insert(step.target_id, provider);
}

/// Drop one provider's record; the skill's entry goes when none remain.
fn remove_provider_entry(state: &mut State, step: &Step) {
    let id = step.skill.as_str();
    let Some(entry) = state.installations.get_mut(id) else {
        return;
    };
    entry.providers.remove(&step.target_id);
    if entry.providers.is_empty() {
        state.installations.remove(id);
    }
}

/// Remove `<config>/skills` of a provider the hall no longer lists, only
/// when cleanup left it empty. Never its config dir or a sibling.
fn remove_emptied_skill_dirs(layout: &Layout, available: &[TargetId], warnings: &mut Vec<Warning>) {
    for &target_id in &super::SKILL_TARGETS {
        if available.contains(&target_id) {
            continue;
        }
        let Some(dir) = skill::target_path(target_id, "_")
            .parent()
            .map(|p| layout.root().join(p))
        else {
            continue;
        };
        if fs::is_real_dir(&dir).unwrap_or(false)
            && fs::read_dir(&dir).is_ok_and(|entries| entries.is_empty())
            && let Err(e) = fs::remove_empty_dir(&dir)
        {
            warnings.push(Warning::new(
                "skill.sync.dir_remove_failed",
                dir.to_string(),
                Failure::from(e).what,
            ));
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/skill/sync.rs"]
mod tests;
