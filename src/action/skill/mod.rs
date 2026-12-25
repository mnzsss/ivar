//! `ivar skill` — the hall's shared skills, under `.ivar/skills/`.
//!
//! A skill is a folder whose `SKILL.md` carries `name` and `description`
//! frontmatter; the folder's basename is the skill's id. The skills dir is
//! one of the two committed children of `.ivar/` (see
//! [`crate::store::layout::gitignore_lines`]), so a team's skills survive
//! clones.
//!
//! Commands in this module manage hall and local skills: adding, creating,
//! detaching, listing, updating, synchronising to provider targets, checking
//! status, doctoring, and removing skills.

pub mod add;
pub mod create;
pub mod detach;
pub mod doctor;
pub(crate) mod download;
pub mod enumerate;
mod exclude;
pub(in crate::action) mod install;
pub mod list;
pub mod remove;
pub(crate) mod root_links;
pub mod source;
pub mod status;
pub mod sync;
pub mod toggle;
pub mod update;

use std::io::Write;

use camino::{Utf8Path, Utf8PathBuf};

use crate::domain::feature::Feature;
use crate::domain::session::SessionState;
use crate::error::{Failure, FixAction, Warning};
use crate::infra::fs;
use crate::store::layout::Layout;

use crate::domain::skill_sync::TargetId;
use crate::store::manifest::Manifest;

/// Native provider targets supported for skill materialisation.
pub(crate) const SKILL_TARGETS: [TargetId; 4] = [
    TargetId::Claude,
    TargetId::OpenCode,
    TargetId::Omp,
    TargetId::Codex,
];

/// The skill targets of the hall's available providers, in `TargetId`
/// order (Claude, OpenCode, Omp, Codex). The manifest is the single source.
pub(crate) fn available_targets(manifest: &Manifest) -> Vec<TargetId> {
    SKILL_TARGETS
        .into_iter()
        .filter(|target| {
            manifest
                .providers()
                .available()
                .iter()
                .any(|provider| TargetId::from(*provider) == *target)
        })
        .collect()
}

/// The `context.skill_filter_bypassed_at_root` warning: with
/// `skills.expose_at_root` on, a profile's `skills` filter narrows a session's
/// view dir but not the hall root, which a harness reads whatever the profile
/// says. Empty when the option is off or no profile filters skills.
pub(crate) fn profile_filter_warnings(manifest: &Manifest) -> Vec<Warning> {
    if !manifest.expose_skills_at_root() {
        return Vec::new();
    }
    manifest
        .context_profiles()
        .profiles
        .iter()
        .filter(|(_, profile)| profile.skills.is_some())
        .map(|(name, _)| {
            Warning::new(
                "context.skill_filter_bypassed_at_root",
                format!("profile {name}"),
                "`skills.expose_at_root` is on: the profile's `skills` filter does not hide the skills linked at the hall root, which a thread opened there reads whatever the profile says",
            )
        })
        .collect()
}

/// Find the single top-level directory in `temp_dir` if present; otherwise `temp_dir`.
pub(in crate::action) fn find_repo_root(temp_dir: &Utf8Path) -> Utf8PathBuf {
    if let Ok(entries) = fs::read_dir(temp_dir) {
        let dirs: Vec<_> = entries
            .into_iter()
            .filter(|p| fs::is_dir(p).unwrap_or(false))
            .collect();
        if dirs.len() == 1 {
            return dirs
                .first()
                .cloned()
                .unwrap_or_else(|| temp_dir.to_path_buf());
        }
    }
    temp_dir.to_path_buf()
}

/// The `skill.not_found` failure shared by every action that looks a skill
/// id up via [`enumerate::resolve`].
pub(super) fn skill_not_found(
    ctx: &crate::action::Ctx,
    layout: &Layout,
    verb: &str,
    id: &str,
) -> Failure {
    let mut failure = Failure::blocked(
        "skill.not_found",
        format!("skill `{id}` does not exist in this hall"),
    )
    .expected("a skill directory in either skills root")
    .actual(format!(
        "no directory at `{}` or `{}`",
        layout.hall_skills_local().join(id),
        layout.hall_skills().join(id)
    ));
    if let Some(command) = crate::action::global::global_command(ctx, verb, id) {
        failure.actual = Some("it is a global skill".to_owned());
        failure = failure.fix(crate::action::global::global_fix(verb, command));
    } else {
        failure = failure.fix(FixAction::safe(
            "skill.list",
            "List available skills to find the correct id.",
        ));
    }
    failure
}

/// Extract gzipped tarball bytes into `target_dir` using system `tar`.
pub(super) fn extract_tarball_into(
    data: &[u8],
    target_dir: &camino::Utf8Path,
) -> std::io::Result<()> {
    let mut child = std::process::Command::new("tar")
        .args(["xzf", "-"])
        .current_dir(target_dir.as_std_path())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;

    if let Some(mut stdin) = child.stdin.take() {
        match stdin.write_all(data) {
            // `tar` stops at the end of the archive and may leave padding
            // unread. Its exit status says whether everything came out.
            Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => {}
            written => written?,
        }
    }

    let status = child.wait()?;

    if !status.success() {
        return Err(std::io::Error::other("tar extraction failed"));
    }

    Ok(())
}

/// Re-materialise the view dir of every live session, so a skill that was
/// created, added, removed, enabled or disabled shows up (or goes away) there
/// without restarting the session.
///
/// This is the idempotent step `session connect` runs, against each session's
/// own provider and recorded profile, so a profile that excludes a skill keeps
/// excluding it. A session that cannot be refreshed becomes a
/// `skill.session_not_refreshed` warning and never fails the command. Returns
/// the number of sessions refreshed with the warnings.
pub(crate) fn refresh_live_sessions(layout: &Layout, manifest: &Manifest) -> (u64, Vec<Warning>) {
    use crate::action::session::{lookup, view};

    let mut warnings = Vec::new();
    let sessions = match lookup::list_all(layout) {
        Ok(sessions) => sessions,
        Err(failure) => {
            warnings.push(Warning::new(
                "skill.session_not_refreshed",
                layout.root().to_string(),
                format!("could not list live sessions ({})", failure.what),
            ));
            return (0, warnings);
        }
    };
    let mut refreshed = 0u64;
    for session in sessions {
        let id = session.id.to_string();
        if !session.view_dir.exists() {
            continue;
        }
        let provider = session
            .state
            .as_ref()
            .map(SessionState::provider)
            .unwrap_or_else(|| manifest.providers().default_provider());
        let feature = match &session.feature {
            Some(name) => match Feature::read(layout, name) {
                Ok(Some(feature)) => Some(feature),
                Ok(None) => {
                    warnings.push(not_refreshed(&id, "its feature record is missing"));
                    continue;
                }
                Err(failure) => {
                    warnings.push(not_refreshed(
                        &id,
                        &format!("its feature record is unreadable: {}", failure.what),
                    ));
                    continue;
                }
            },
            None => None,
        };
        match view::materialise(
            layout,
            manifest,
            feature.as_ref(),
            provider,
            &session.view_dir,
        ) {
            Ok(report) => {
                refreshed += 1;
                warnings.extend(report.warnings);
            }
            Err(failure) => warnings.push(not_refreshed(&id, &failure.what)),
        }
    }
    (refreshed, warnings)
}

/// Read the manifest and refresh every live session. A manifest that cannot be
/// read becomes a `skill.session_not_refreshed` warning, not an error: the
/// skill change itself already succeeded.
pub(crate) fn refresh_after_change(layout: &Layout) -> (u64, Vec<Warning>) {
    match super::read_manifest(layout) {
        Ok(manifest) => refresh_with_manifest(layout, &manifest),
        Err(failure) => (
            0,
            vec![Warning::new(
                "skill.session_not_refreshed",
                layout.root().to_string(),
                format!(
                    "could not read the manifest to refresh live sessions ({})",
                    failure.what
                ),
            )],
        ),
    }
}

/// [`refresh_after_change`] for a caller that already read the manifest.
pub(crate) fn refresh_with_manifest(layout: &Layout, manifest: &Manifest) -> (u64, Vec<Warning>) {
    // Keep the hall-root links (`skills.expose_at_root`) in step with the
    // change before the sessions are refreshed.
    let mut warnings = Vec::new();
    match sync::reconcile_with_paths(layout, manifest, &mut warnings) {
        Ok((steps, written)) => {
            // `skill.unknown_repo` is for `doctor` and `sync` to report.
            warnings.retain(|w| w.code != "skill.unknown_repo");
            // The state file it wrote must not be left pending.
            if steps > 0 {
                warnings.extend(sync::sync_changes(layout, &written));
            }
        }
        Err(failure) => warnings.push(Warning::new(
            "skill.sync.step_failed",
            layout.root().to_string(),
            format!(
                "could not update the hall-root skill links ({})",
                failure.what
            ),
        )),
    }
    let (refreshed, more) = refresh_live_sessions(layout, manifest);
    warnings.extend(more);
    (refreshed, warnings)
}

fn not_refreshed(id: &str, why: &str) -> Warning {
    Warning::new(
        "skill.session_not_refreshed",
        id.to_owned(),
        format!(
            "could not refresh this session's skills ({why}); reconnect it with `ivar session connect {id}`"
        ),
    )
}
